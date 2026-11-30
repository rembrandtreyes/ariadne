#!/usr/bin/env python3
"""Build a compiler-backed SCIP index of C# sources.

    python3 bench/oracle/csharp_index.py <checkout_dir> <out.scip> --config '<json>'

`scip-dotnet`, Sourcegraph's indexer built on Roslyn, loads the project
through MSBuild, restores its packages and writes what the compiler
resolved at every name. Its index gives definitions no enclosing range,
which the harness needs to know which function a call is written in. The
extents come from Roslyn too: a small program (EXTENTS_PROGRAM, below)
parses each indexed file with the compiler's own parser and reports the
span of every method, constructor, destructor, operator, accessor and
local function by the position of its name. A definition in the index at
that position gets that span as its enclosing range.

The config names the project:

    {"project": "YamlDotNet/YamlDotNet.csproj"}    relative to the checkout

A project that targets several frameworks is indexed once, for the
framework MSBuild loads first. Preprocessor branches that framework does
not take are not in the index; to find the extents of the ones it does
take, each file is parsed with no symbols defined, with every symbol its
directives name defined, and with the symbols of a modern .NET target, and
a definition takes its span from any parse that has a declaration named at
its position. Positions do not move between parses, only which text is
code.

Needs the .NET 8 SDK (`apt-get install dotnet-sdk-8.0` on Ubuntu 24.04).
scip-dotnet is installed as a dotnet tool of version SCIP_DOTNET, and the
extents program is built against Microsoft.CodeAnalysis.CSharp of version
ROSLYN, both from NuGet, under `.cache/tools/dotnet/`. Only the Python
standard library is used.
"""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import kotlin_index  # noqa: E402
import scip  # noqa: E402

TOOLS = os.path.join(HERE, ".cache", "tools", "dotnet")
SCIP_DOTNET = "0.2.16"
ROSLYN = "4.8.0"
DOTNET_MAJOR = "8"
LINES_SHOWN = 40

EXTENTS_PROJECT = f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net{DOTNET_MAJOR}.0</TargetFramework>
    <Nullable>enable</Nullable>
    <AssemblyName>csharp_extents</AssemblyName>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Microsoft.CodeAnalysis.CSharp" Version="{ROSLYN}" />
  </ItemGroup>
</Project>
"""

# Reads paths relative to args[0], one per line, on standard input. Writes
# one JSON array per file: [path, [[line, col, start_line, start_col,
# end_line, end_col], ...]], positions 0-based in UTF-16 units as Roslyn
# counts them, which is what scip-dotnet writes too.
EXTENTS_PROGRAM = r"""
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

static class Program
{
    static readonly string[] Modern =
    {
        "NET", "NETCOREAPP", "NET8_0", "DEBUG", "TRACE",
        "NET5_0_OR_GREATER", "NET6_0_OR_GREATER", "NET7_0_OR_GREATER", "NET8_0_OR_GREATER",
        "NETCOREAPP1_0_OR_GREATER", "NETCOREAPP1_1_OR_GREATER", "NETCOREAPP2_0_OR_GREATER",
        "NETCOREAPP2_1_OR_GREATER", "NETCOREAPP2_2_OR_GREATER", "NETCOREAPP3_0_OR_GREATER",
        "NETCOREAPP3_1_OR_GREATER",
    };

    static IEnumerable<SyntaxToken> Names(SyntaxNode node)
    {
        switch (node)
        {
            case MethodDeclarationSyntax m: yield return m.Identifier; break;
            case ConstructorDeclarationSyntax c: yield return c.Identifier; break;
            case DestructorDeclarationSyntax d: yield return d.Identifier; break;
            case OperatorDeclarationSyntax o: yield return o.OperatorToken; break;
            case ConversionOperatorDeclarationSyntax c: yield return c.Type.GetFirstToken(); break;
            case LocalFunctionStatementSyntax l: yield return l.Identifier; break;
            case AccessorDeclarationSyntax a: yield return a.Keyword; break;
            case IndexerDeclarationSyntax i: yield return i.ThisKeyword; break;
            case TypeDeclarationSyntax t when t.ParameterList != null: yield return t.Identifier; break;
        }
    }

    static void Collect(SyntaxTree tree, SortedDictionary<(int, int), int[]> found)
    {
        foreach (var node in tree.GetRoot().DescendantNodes())
        {
            foreach (var name in Names(node))
            {
                if (name.IsMissing) continue;
                var at = name.GetLocation().GetLineSpan().StartLinePosition;
                var span = tree.GetLineSpan(node.Span);
                found.TryAdd((at.Line, at.Character), new[]
                {
                    at.Line, at.Character,
                    span.StartLinePosition.Line, span.StartLinePosition.Character,
                    span.EndLinePosition.Line, span.EndLinePosition.Character,
                });
            }
        }
    }

    static int Main(string[] args)
    {
        var root = args[0];
        var preview = new CSharpParseOptions(LanguageVersion.Preview);
        string? relative;
        while ((relative = Console.In.ReadLine()) != null)
        {
            if (relative.Length == 0) continue;
            var text = File.ReadAllText(Path.Combine(root, relative));
            var plain = CSharpSyntaxTree.ParseText(text, preview);
            var named = plain.GetRoot().DescendantNodes(descendIntoTrivia: true)
                .OfType<ConditionalDirectiveTriviaSyntax>()
                .SelectMany(d => d.Condition.DescendantNodesAndSelf().OfType<IdentifierNameSyntax>())
                .Select(n => n.Identifier.ValueText)
                .Distinct()
                .ToArray();
            var found = new SortedDictionary<(int, int), int[]>();
            Collect(plain, found);
            foreach (var symbols in new[] { named, Modern })
            {
                if (symbols.Length > 0)
                    Collect(CSharpSyntaxTree.ParseText(text, preview.WithPreprocessorSymbols(symbols)), found);
            }
            Console.Out.WriteLine(JsonSerializer.Serialize(new object[] { relative, found.Values.ToArray() }));
        }
        return 0;
    }
}
"""


def log(message):
    print(f"csharp_index: {message}", file=sys.stderr)


def log_lines(lines):
    for line in lines[:LINES_SHOWN]:
        log("  " + line)
    if len(lines) > LINES_SHOWN:
        log(f"  … {len(lines) - LINES_SHOWN} more")


def _env():
    env = dict(os.environ)
    env.update(DOTNET_CLI_TELEMETRY_OPTOUT="1", DOTNET_NOLOGO="1", DOTNET_SKIP_FIRST_TIME_EXPERIENCE="1")
    return env


def _run(cmd, cwd=None, stdin=None):
    result = subprocess.run(
        cmd, cwd=cwd, input=stdin, env=_env(), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
    )
    return result.returncode, result.stdout


def _check_sdk():
    code, output = _run(["dotnet", "--version"])
    if code != 0 or not output.strip().startswith(DOTNET_MAJOR + "."):
        sys.exit(f"the .NET {DOTNET_MAJOR} SDK is needed (apt-get install dotnet-sdk-{DOTNET_MAJOR}.0); found {output.strip()}")
    return output.strip()


def ensure_scip_dotnet():
    folder = os.path.join(TOOLS, f"scip-dotnet-{SCIP_DOTNET}")
    binary = os.path.join(folder, "scip-dotnet")
    if not os.path.exists(binary):
        log(f"installing scip-dotnet {SCIP_DOTNET}")
        code, output = _run(["dotnet", "tool", "install", "scip-dotnet", "--version", SCIP_DOTNET, "--tool-path", folder])
        if code != 0:
            log_lines(output.split("\n"))
            sys.exit("could not install scip-dotnet")
    return binary


def ensure_extents():
    source = EXTENTS_PROJECT + EXTENTS_PROGRAM
    digest = hashlib.sha256(source.encode()).hexdigest()[:12]
    folder = os.path.join(TOOLS, f"csharp-extents-{digest}")
    binary = os.path.join(folder, "bin", "csharp_extents.dll")
    if os.path.exists(binary):
        return binary
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, "csharp_extents.csproj"), "w") as handle:
        handle.write(EXTENTS_PROJECT)
    with open(os.path.join(folder, "Program.cs"), "w") as handle:
        handle.write(EXTENTS_PROGRAM)
    log(f"building the extents program against Microsoft.CodeAnalysis.CSharp {ROSLYN}")
    code, output = _run(
        ["dotnet", "build", "-nologo", "-v", "q", "-c", "Release", "-o", os.path.join(folder, "bin")], cwd=folder
    )
    if code != 0 or not os.path.exists(binary):
        log_lines(output.split("\n"))
        sys.exit("could not build the extents program")
    return binary


def extents_of(binary, checkout, paths):
    """{path: {(line, col): (start_line, start_col, end_line, end_col)}}"""
    code, output = _run(["dotnet", binary, checkout], stdin="\n".join(paths) + "\n")
    if code != 0:
        log_lines(output.split("\n"))
        sys.exit("the extents program failed")
    table = {}
    for line in output.split("\n"):
        if not line.startswith("["):
            continue
        path, rows = json.loads(line)
        table[path] = {(row[0], row[1]): tuple(row[2:]) for row in rows}
    return table


def _with_extents(data, table):
    """The index with callable definitions given their enclosing range.

    Returns the new index and the callable definitions left without one.
    """
    field = kotlin_index._field
    varint = kotlin_index._varint
    out = bytearray()
    unmatched = []
    for number, wire, value in scip._fields(data):
        if number != 2:
            out += field(number, wire, value)
            continue
        parts = list(scip._fields(value))
        path = next((bytes(v).decode("utf-8") for n, _w, v in parts if n == 1), "")
        extents = table.get(path, {})
        document = bytearray()
        for n, w, v in parts:
            if n == 2:
                occ = scip._occurrence(v)
                if occ is not None and occ.is_definition and scip.is_callable(occ.symbol):
                    extent = extents.get((occ.line, occ.col))
                    if extent is None:
                        unmatched.append(f"{path}:{occ.line + 1}:{occ.col + 1} {occ.symbol}")
                    else:
                        v = bytes(v) + field(7, 2, b"".join(varint(x) for x in extent))
            document += field(n, w, v)
        out += field(2, 2, document)
    return bytes(out), unmatched


def build(checkout, out, config):
    """Index the C# project of `checkout` into the SCIP file `out`."""
    checkout = os.path.realpath(checkout)
    out = os.path.abspath(out)
    sdk = _check_sdk()
    project = config.get("project")
    if not project or not os.path.isfile(os.path.join(checkout, project)):
        sys.exit(f"project not found: {project}")
    scip_dotnet = ensure_scip_dotnet()
    extents_program = ensure_extents()

    work = tempfile.mkdtemp(prefix="csharp-index-")
    partial = os.path.join(work, "index.scip")
    # scip-dotnet restores whatever project or solution is in its working
    # directory, which need not be there; the project is restored here.
    log(f"restoring {project}")
    code, output = _run(["dotnet", "restore", project, "-p:EnableWindowsTargeting=true"], cwd=checkout)
    if code != 0:
        log_lines([line for line in output.split("\n") if line.strip()])
        sys.exit(f"dotnet restore failed ({code}); no index written")
    log(f"indexing {project} with scip-dotnet {SCIP_DOTNET} on the .NET SDK {sdk}")
    start = time.perf_counter()
    code, output = _run(
        [
            scip_dotnet,
            "index",
            project,
            "--output",
            partial,
            "--working-directory",
            checkout,
            "--skip-dotnet-restore",
        ],
        cwd=checkout,
    )
    seconds = time.perf_counter() - start
    lines = [line for line in output.split("\n") if line.strip()]
    # MSBuild failing on the project leaves the compiler without some of
    # its references, and the index without what it would have resolved.
    errors = [line for line in lines if " error " in line or "fail:" in line]
    if code != 0 or not os.path.exists(partial) or errors:
        log_lines(errors or lines)
        sys.exit(f"scip-dotnet failed ({code}); no index written")

    documents = scip.read_index(partial)
    paths = sorted(doc.path for doc in documents)
    outside = [path for path in paths if os.path.isabs(path) or path.startswith("..")]
    if outside:
        log_lines(outside)
        sys.exit("the index has documents outside the checkout")
    table = extents_of(extents_program, checkout, paths)
    with open(partial, "rb") as handle:
        data, unmatched = _with_extents(memoryview(handle.read()), table)
    if unmatched:
        log(f"{len(unmatched)} callable definitions have no declaration at their position:")
        log_lines(unmatched)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "wb") as handle:
        handle.write(data)
    shutil.rmtree(work)

    occurrences = [occ for doc in scip.read_index(out) for occ in doc.occurrences]
    definitions = [occ for occ in occurrences if occ.is_definition]
    return {
        "out": out,
        "dotnet_sdk": sdk,
        "scip_dotnet": SCIP_DOTNET,
        "roslyn": ROSLYN,
        "index_seconds": round(seconds, 1),
        "documents": len(documents),
        "occurrences": len(occurrences),
        "definitions": len(definitions),
        "callable_definitions": sum(1 for occ in definitions if scip.is_callable(occ.symbol)),
        "callable_definitions_without_extent": len(unmatched),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("checkout", help="root of the repository checkout; document paths are relative to it")
    parser.add_argument("out", help="SCIP file to write")
    parser.add_argument("--config", required=True, help="a JSON object, or the path of a file holding one")
    args = parser.parse_args()
    if os.path.isfile(args.config):
        with open(args.config) as handle:
            config = json.load(handle)
    else:
        config = json.loads(args.config)
    summary = build(args.checkout, args.out, config)
    json.dump(summary, sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    main()
