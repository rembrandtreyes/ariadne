#!/usr/bin/env python3
"""Build a compiler-backed SCIP index of Kotlin sources.

    python3 bench/oracle/kotlin_index.py <checkout_dir> <out.scip> --config '<json>'

The Kotlin compiler runs over the source roots with Sourcegraph's SemanticDB
compiler plugin, which writes down what the compiler resolved at every name,
and `scip-java index-semanticdb` turns those files into one SCIP index whose
document paths are relative to the checkout. See TOOLCHAINS for the plugin's
successor, which can be asked for instead.

The config names what the compile needs:

    {
      "source_roots": ["moshi/src/main/java"],             relative to the checkout
      "classpath": ["com.squareup.okio:okio-jvm:3.16.4"],  Maven coordinates
      "jvm_target": "1.8",                                 optional
      "common_roots": ["lib/src/commonMain/kotlin"],       optional, see below
      "args": ["-opt-in=kotlin.RequiresOptIn"],            optional compiler flags
      "plugin": "semanticdb-kotlinc",                      optional, see TOOLCHAINS
      "kotlin": "2.2.0"                                    optional, see TOOLCHAINS
    }

`common_roots` are the source roots of a multiplatform module that hold its
`expect` declarations. They are compiled together with `source_roots`, which
hold the `actual` ones, as one JVM compilation.

Java files under the source roots are visible to the compiler, so calls from
Kotlin into them resolve, but only Kotlin files become documents.

The plugin writes its files after the compiler's front end has accepted the
whole module. One compile error anywhere therefore means no index at all,
and this script fails rather than write a partial one.

Everything downloaded (compiler, plugin, scip-java, the libraries of the
classpath) comes from Maven Central through `mvn` and is kept under
`.cache/tools/kotlin/`. Only the Python standard library is used.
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
import scip  # noqa: E402

TOOLS = os.path.join(HERE, ".cache", "tools", "kotlin")

# A plugin reaches into the compiler's internals, so it runs with the one
# compiler release it was built against. Each toolchain is a plugin, named by
# its compiler plugin id, with that compiler and the converter of its kind.
#
# semanticdb-kotlinc 0.6.0 is the last release of the SemanticDB plugin and
# was built with Kotlin 2.2.0; under 2.1.21, 2.2.21 and 2.3.0 it fails with a
# linkage error. scip-java 0.12.3 is the last release published as
# com.sourcegraph. This plugin gives definitions no enclosing range.
#
# scip-kotlinc is the same plugin after the project moved to org.scip-code.
# It writes SCIP directly, one file per source file, gives every definition
# its enclosing range, and names some symbols differently: an extension
# function is `pkg/Receiver#name().`, a property getter `prop.get().`.
TOOLCHAINS = {
    "semanticdb-kotlinc": {
        "kotlin": "2.2.0",
        "plugin": "com.sourcegraph:semanticdb-kotlinc:0.6.0",
        "shards": ("semanticdb", ".semanticdb"),
        "converter": "com.sourcegraph:scip-java_2.13:0.12.3",
        "converter_main": "com.sourcegraph.scip_java.ScipJava",
        "convert": "index-semanticdb",
    },
    "scip-kotlinc": {
        "kotlin": "2.4.21",
        "plugin": "org.scip-code:scip-kotlinc:0.13.2",
        "shards": ("scip", ".scip"),
        "converter": "org.scip-code:scip-java:0.13.2",
        "converter_main": "org.scip_code.scip_java.ScipJava",
        "convert": "aggregate",
    },
}
DEFAULT_PLUGIN = "semanticdb-kotlinc"
DEPENDENCY_PLUGIN = "org.apache.maven.plugins:maven-dependency-plugin:3.7.0"
COMPILER_MAIN = "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler"

# Plugin and converter get Kotlin's own libraries from the compiler they run
# with, not the versions they were published against. The converters depend
# on a whole Kotlin compiler, for driving Gradle and Maven builds; converting
# needs none of it.
NOT_KOTLIN = ("org.jetbrains.kotlin:*",)

# What the plugins print while naming symbols: the first once per file that
# declares a top-level function or property, whose owner is then the package;
# the second for each inherited or Java method, whose overload index is then
# left out. Neither stops a symbol from being written.
PLUGIN_NOISE = ("unknown symbol kind FirFileSymbol", "methodDisambiguator: ")

MAVEN_ATTEMPTS = 6
LINES_SHOWN = 40


def log(message):
    print(f"kotlin_index: {message}", file=sys.stderr)


def log_lines(lines):
    for line in lines[:LINES_SHOWN]:
        log("  " + line)
    if len(lines) > LINES_SHOWN:
        log(f"  … {len(lines) - LINES_SHOWN} more")


# --------------------------------------------------------------------------
# Maven
# --------------------------------------------------------------------------


def _stub_pom(coordinates, excludes):
    exclusions = ""
    if excludes:
        items = "".join(
            "<exclusion><groupId>%s</groupId><artifactId>%s</artifactId></exclusion>" % tuple(e.split(":"))
            for e in excludes
        )
        exclusions = f"<exclusions>{items}</exclusions>"
    dependencies = []
    for coordinate in coordinates:
        parts = coordinate.split(":")
        if len(parts) != 3:
            sys.exit(f"not a Maven coordinate (group:artifact:version): {coordinate}")
        dependencies.append(
            "    <dependency><groupId>%s</groupId><artifactId>%s</artifactId><version>%s</version>%s</dependency>"
            % (*parts, exclusions)
        )
    return (
        '<project xmlns="http://maven.apache.org/POM/4.0.0">\n'
        "  <modelVersion>4.0.0</modelVersion>\n"
        "  <groupId>bench.oracle</groupId>\n"
        "  <artifactId>kotlin-index-classpath</artifactId>\n"
        "  <version>1</version>\n"
        "  <packaging>pom</packaging>\n"
        "  <dependencies>\n" + "\n".join(dependencies) + "\n  </dependencies>\n"
        "</project>\n"
    )


def resolve(coordinates, excludes=()):
    """Jar paths of the coordinates and all they depend on, downloaded once.

    Where two coordinates lead to different versions of one library, the
    version named directly, or else reached first, is the one used (Maven's
    nearest-wins rule).
    """
    if not coordinates:
        return []
    pom = _stub_pom(coordinates, excludes)
    digest = hashlib.sha256((DEPENDENCY_PLUGIN + pom).encode()).hexdigest()[:16]
    listing = os.path.join(TOOLS, "resolved", digest + ".txt")
    if os.path.exists(listing):
        with open(listing) as handle:
            jars = [line for line in handle.read().split("\n") if line]
        if all(os.path.exists(jar) for jar in jars):
            return jars
    work = os.path.join(TOOLS, "resolved", digest)
    os.makedirs(work, exist_ok=True)
    with open(os.path.join(work, "pom.xml"), "w") as handle:
        handle.write(pom)
    classpath_file = os.path.join(work, "classpath.txt")
    cmd = [
        "mvn",
        "--quiet",
        "--batch-mode",
        "--file",
        os.path.join(work, "pom.xml"),
        "-Dmaven.repo.local=" + os.path.join(TOOLS, "m2"),
        DEPENDENCY_PLUGIN + ":build-classpath",
        "-Dmdep.outputFile=" + classpath_file,
        "-Dmdep.pathSeparator=\n",
    ]
    log("resolving " + " ".join(coordinates))
    for attempt in range(1, MAVEN_ATTEMPTS + 1):
        result = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        if result.returncode == 0:
            break
        # Maven Central answers 429 when asked too fast. What was downloaded
        # so far stays in the local repository, so a retry gets further.
        if attempt == MAVEN_ATTEMPTS:
            sys.stderr.write(result.stdout)
            sys.exit(f"mvn could not resolve: {' '.join(coordinates)}")
        wait = 15 * attempt
        log(f"mvn failed (attempt {attempt} of {MAVEN_ATTEMPTS}), retrying in {wait} s")
        time.sleep(wait)
    with open(classpath_file) as handle:
        jars = [line for line in handle.read().split("\n") if line]
    with open(listing, "w") as handle:
        handle.write("\n".join(jars) + "\n")
    shutil.rmtree(work)
    return jars


# --------------------------------------------------------------------------
# Compile and convert
# --------------------------------------------------------------------------


def _files(root, suffix):
    found = []
    for folder, _dirs, names in os.walk(root):
        for name in names:
            if name.endswith(suffix):
                found.append(os.path.join(folder, name))
    return sorted(found)


def _java(classpath, main, args, cwd):
    """Run a Java program. Returns its exit code and the lines it printed."""
    result = subprocess.run(
        ["java", "-cp", os.pathsep.join(classpath), main, *args],
        cwd=cwd,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    # The JVM announces JAVA_TOOL_OPTIONS and the like on every start.
    lines = [line for line in result.stdout.split("\n") if line.strip() and not line.startswith("Picked up ")]
    return result.returncode, lines


def _compiler_args(checkout, config, sources, common, libraries, plugin_id, plugin, work):
    args = [
        "-no-stdlib",
        "-no-reflect",
        "-nowarn",
        "-classpath",
        os.pathsep.join(libraries),
        "-d",
        os.path.join(work, "classes"),
        "-Xplugin=" + ",".join(plugin),
        "-P",
        f"plugin:{plugin_id}:sourceroot={checkout}",
        "-P",
        f"plugin:{plugin_id}:targetroot={os.path.join(work, 'target')}",
    ]
    if config.get("jvm_target"):
        args += ["-jvm-target", str(config["jvm_target"])]
    if common:
        args += ["-Xmulti-platform", "-Xcommon-sources=" + ",".join(common)]
    # Java files are resolved against, not compiled.
    roots = config.get("common_roots", []) + config["source_roots"]
    java_roots = [os.path.join(checkout, root) for root in roots if _files(os.path.join(checkout, root), ".java")]
    if java_roots:
        args.append("-Xjava-source-roots=" + ",".join(java_roots))
    return args + config.get("args", []) + sources


# --------------------------------------------------------------------------
# Ranges as scip.py reads them
# --------------------------------------------------------------------------

# scip-java 0.13 writes an occurrence's range and enclosing range as messages
# (scip.proto: single_line_range=8, multi_line_range=9 and, for the enclosing
# range, 10 and 11). scip.py reads the older packed lists, fields 1 and 7,
# which remain valid SCIP. The index is rewritten to carry those.
TYPED_RANGES = {8: 1, 9: 1, 10: 7, 11: 7}


def _varint(value):
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def _field(number, wire, value):
    key = _varint((number << 3) | wire)
    if wire == 0:
        return key + _varint(value)
    if wire == 2:
        return key + _varint(len(value)) + bytes(value)
    return key + bytes(value)


def _rewrite(buf, rewriters):
    """A message with some of its fields passed through a function."""
    out = bytearray()
    for number, wire, value in scip._fields(buf):
        if number in rewriters and wire == 2:
            out += rewriters[number](value)
        else:
            out += _field(number, wire, value)
    return bytes(out)


def _packed_range(target, multi_line):
    def convert(buf):
        parts = dict.fromkeys((1, 2, 3, 4), 0)
        for number, _wire, value in scip._fields(buf):
            parts[number] = value
        count = 4 if multi_line else 3
        return _field(target, 2, b"".join(_varint(parts[n]) for n in range(1, count + 1)))

    return convert


def _legacy_ranges(path):
    ranges = {typed: _packed_range(packed, typed in (9, 11)) for typed, packed in TYPED_RANGES.items()}

    def occurrence(buf):
        return _field(2, 2, _rewrite(buf, ranges))

    def document(buf):
        return _field(2, 2, _rewrite(buf, {2: occurrence}))

    with open(path, "rb") as handle:
        data = handle.read()
    with open(path, "wb") as handle:
        handle.write(_rewrite(memoryview(data), {2: document}))


# --------------------------------------------------------------------------
# Build
# --------------------------------------------------------------------------


def _check_index(checkout, out, sources):
    """Counts of what the index holds; every Kotlin file must be a document."""
    documents = scip.read_index(out)
    indexed = {doc.path for doc in documents}
    expected = {os.path.relpath(path, checkout) for path in sources}
    if indexed != expected:
        log_lines(sorted(indexed ^ expected))
        sys.exit("the documents of the index are not the Kotlin files of the source roots")
    occurrences = [occ for doc in documents for occ in doc.occurrences]
    symbols = {occ.symbol for occ in occurrences}
    return {
        "documents": len(documents),
        "occurrences": len(occurrences),
        "definitions": sum(1 for occ in occurrences if occ.is_definition),
        "definitions_with_enclosing_range": sum(
            1 for occ in occurrences if occ.is_definition and occ.enclosing is not None
        ),
        "callable_symbols": sum(1 for symbol in symbols if scip.is_callable(symbol)),
    }


def build(checkout, out, config, keep=False):
    """Index the Kotlin sources of `checkout` into the SCIP file `out`.

    Returns a summary: versions, what the compiler said and counts of what
    the index holds. Exits when the index would not cover every Kotlin file
    under the source roots.
    """
    checkout = os.path.realpath(checkout)
    out = os.path.abspath(out)
    plugin_id = config.get("plugin", DEFAULT_PLUGIN)
    if plugin_id not in TOOLCHAINS:
        sys.exit(f"unknown plugin {plugin_id}; known: {', '.join(TOOLCHAINS)}")
    tools = TOOLCHAINS[plugin_id]
    kotlin = config.get("kotlin", tools["kotlin"])
    if kotlin != tools["kotlin"]:
        log(f"{plugin_id} was built against Kotlin {tools['kotlin']}; it may not load under {kotlin}")
    if not config.get("source_roots"):
        sys.exit("config needs source_roots")
    common = []
    sources = []
    for key, found in (("common_roots", common), ("source_roots", sources)):
        for root in config.get(key, []):
            if not os.path.isdir(os.path.join(checkout, root)):
                sys.exit(f"source root not found: {root}")
            found += _files(os.path.join(checkout, root), ".kt")
    sources = common + sources
    if not sources:
        sys.exit("no Kotlin files under the source roots")

    compiler = resolve([f"org.jetbrains.kotlin:kotlin-compiler-embeddable:{kotlin}"])
    plugin = resolve([tools["plugin"]], NOT_KOTLIN)
    stdlib = f"org.jetbrains.kotlin:kotlin-stdlib:{kotlin}"
    converter = resolve([tools["converter"]], NOT_KOTLIN) + resolve([stdlib])
    # The standard library of the compiler's own version is named directly,
    # so it is used whatever version the libraries were built with.
    libraries = resolve([stdlib, *config.get("classpath", [])])

    # Classes and the plugin's files go to a directory outside the checkout.
    work = tempfile.mkdtemp(prefix="kotlin-index-")
    log(f"compiling {len(sources)} Kotlin files with Kotlin {kotlin} and {tools['plugin']}")
    start = time.perf_counter()
    args = _compiler_args(checkout, config, sources, common, libraries, plugin_id, plugin, work)
    code, lines = _java(compiler, COMPILER_MAIN, args, checkout)
    seconds = time.perf_counter() - start
    lines = [line for line in lines if not line.startswith(PLUGIN_NOISE)]
    errors = [line for line in lines if ": error: " in line or line.startswith(("error: ", "exception: "))]
    if lines:
        log(f"the compiler exited with {code} and said:")
        log_lines(errors or lines)

    # The plugin writes one file per Kotlin file the compiler analysed.
    targetroot = os.path.join(work, "target")
    folder, suffix = tools["shards"]
    missing = []
    for path in sources:
        relative = os.path.relpath(path, checkout)
        if not os.path.exists(os.path.join(targetroot, "META-INF", folder, relative + suffix)):
            missing.append(relative)
    if missing:
        log(f"no plugin output for {len(missing)} of {len(sources)} Kotlin files:")
        log_lines(missing)
        sys.exit(f"no index written; the compiler's output directory is {work}")

    # scip-java makes document paths relative to its working directory. By
    # default it also records every override on the overridden symbol, which
    # makes a base class look like an implementation of its subclasses.
    partial = os.path.join(work, "index.scip")
    convert = [tools["convert"], "--no-parallel", "--no-emit-inverse-relationships", "--output", partial, targetroot]
    status, lines = _java(converter, tools["converter_main"], convert, checkout)
    if status != 0 or not os.path.exists(partial):
        log_lines(lines)
        sys.exit(f"scip-java {tools['convert']} failed ({status}); the plugin's files are in {targetroot}")
    _legacy_ranges(partial)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    shutil.move(partial, out)
    if keep:
        log(f"kept {work}")
    else:
        shutil.rmtree(work)

    summary = {
        "out": out,
        "kotlin": kotlin,
        "plugin": tools["plugin"],
        "scip_java": tools["converter"],
        "kotlin_files": len(sources),
        "compile_seconds": round(seconds, 1),
        "compiler_exit_code": code,
        "compiler_errors": errors,
    }
    summary.update(_check_index(checkout, out, sources))
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("checkout", help="root of the repository checkout; document paths are relative to it")
    parser.add_argument("out", help="SCIP file to write")
    parser.add_argument("--config", required=True, help="a JSON object, or the path of a file holding one")
    parser.add_argument("--keep", action="store_true", help="keep the compiler's class files and the plugin's output")
    args = parser.parse_args()
    if os.path.isfile(args.config):
        with open(args.config) as handle:
            config = json.load(handle)
    else:
        config = json.loads(args.config)
    summary = build(args.checkout, args.out, config, keep=args.keep)
    json.dump(summary, sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    main()
