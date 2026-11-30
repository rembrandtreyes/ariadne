#!/usr/bin/env python3
"""Build a compiler-backed SCIP index of Java sources.

    python3 bench/oracle/java_index.py <checkout_dir> <out.scip> --config '<json>'

javac compiles the source roots with the `scip-javac` compiler plugin of
scip-java, which writes down what the compiler resolved at every name, one
file per source file, and `scip-java aggregate` joins those files into one
SCIP index whose document paths are relative to the checkout. These are the
plugin and converter `kotlin_index.py` uses for Kotlin, at the same release.

The config names what the compile needs:

    {
      "source_roots": ["src/main/java"],        relative to the checkout
      "classpath": ["org.jspecify:jspecify:1.0.0"],   Maven coordinates
      "release": "8",                           javac --release
      "exclude": ["module-info.java"],          file names left out
      "args": ["-parameters"]                   optional compiler flags
    }

`exclude` is for files that are not part of the one compilation the
source roots make, such as a `module-info.java`, whose module would need
its dependencies on a module path.

The plugin writes its files after the compiler has attributed the whole
compilation. One compile error anywhere therefore means no index at all,
and this script fails rather than write a partial one.

The compiler is the JDK's own `javac`, of the major version JAVAC_MAJOR;
the script refuses another. Plugin, converter and the libraries of the
classpath come from Maven Central through `mvn`, as for `kotlin_index.py`,
and are kept with its downloads under `.cache/tools/kotlin/`. Only the
Python standard library is used.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import kotlin_index  # noqa: E402
import scip  # noqa: E402

PLUGIN = "org.scip-code:scip-javac:0.13.2"
CONVERTER = "org.scip-code:scip-java:0.13.2"
CONVERTER_MAIN = "org.scip_code.scip_java.ScipJava"
# The converter is published with a Kotlin dependency it does not use for
# aggregating; its standard library is named directly instead.
CONVERTER_STDLIB = "org.jetbrains.kotlin:kotlin-stdlib:2.4.21"
JAVAC_MAJOR = 21


def log(message):
    print(f"java_index: {message}", file=sys.stderr)


def javac_major():
    result = subprocess.run(["javac", "-version"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    match = re.search(r"javac (\d+)", result.stdout)
    return int(match.group(1)) if match else None


def build(checkout, out, config, keep=False):
    """Index the Java sources of `checkout` into the SCIP file `out`.

    Returns a summary: versions, what the compiler said and counts of what
    the index holds. Exits when the index would not cover every Java file
    the compile was given.
    """
    checkout = os.path.realpath(checkout)
    out = os.path.abspath(out)
    major = javac_major()
    if major != JAVAC_MAJOR:
        sys.exit(f"javac {JAVAC_MAJOR} is needed; found {major}")
    if not config.get("source_roots"):
        sys.exit("config needs source_roots")
    excluded = set(config.get("exclude", []))
    sources = []
    for root in config["source_roots"]:
        if not os.path.isdir(os.path.join(checkout, root)):
            sys.exit(f"source root not found: {root}")
        sources += [
            path
            for path in kotlin_index._files(os.path.join(checkout, root), ".java")
            if os.path.basename(path) not in excluded
        ]
    if not sources:
        sys.exit("no Java files under the source roots")

    plugin = kotlin_index.resolve([PLUGIN])
    converter = kotlin_index.resolve([CONVERTER], kotlin_index.NOT_KOTLIN) + kotlin_index.resolve(
        [CONVERTER_STDLIB]
    )
    libraries = kotlin_index.resolve(config.get("classpath", []))

    work = tempfile.mkdtemp(prefix="java-index-")
    targetroot = os.path.join(work, "target")
    argfile = os.path.join(work, "sources.txt")
    with open(argfile, "w") as handle:
        handle.write("\n".join('"%s"' % path for path in sources) + "\n")
    args = [
        "javac",
        "-encoding",
        "UTF-8",
        "-proc:none",
        "-implicit:none",
        "-nowarn",
        "-Xlint:none",
        "-d",
        os.path.join(work, "classes"),
        "-processorpath",
        os.pathsep.join(plugin),
        f"-Xplugin:scip -sourceroot:{checkout} -targetroot:{targetroot}",
    ]
    if libraries:
        args += ["-classpath", os.pathsep.join(libraries)]
    if config.get("release"):
        args += ["--release", str(config["release"])]
    args += config.get("args", []) + ["@" + argfile]
    log(f"compiling {len(sources)} Java files with javac {major} and {PLUGIN}")
    start = time.perf_counter()
    result = subprocess.run(args, cwd=checkout, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    seconds = time.perf_counter() - start
    lines = [line for line in result.stdout.split("\n") if line.strip() and not line.startswith("Picked up ")]
    errors = [line for line in lines if ": error: " in line]
    if result.returncode != 0:
        kotlin_index.log_lines(errors or lines)
        sys.exit(f"javac failed ({result.returncode}); no index written")

    missing = []
    for path in sources:
        relative = os.path.relpath(path, checkout)
        if not os.path.exists(os.path.join(targetroot, "META-INF", "scip", relative + ".scip")):
            missing.append(relative)
    if missing:
        log(f"no plugin output for {len(missing)} of {len(sources)} Java files:")
        kotlin_index.log_lines(missing)
        sys.exit(f"no index written; the compiler's output directory is {work}")

    # As for Kotlin: paths relative to the working directory, and no
    # override recorded on the overridden symbol.
    partial = os.path.join(work, "index.scip")
    convert = ["aggregate", "--no-parallel", "--no-emit-inverse-relationships", "--output", partial, targetroot]
    status, lines = kotlin_index._java(converter, CONVERTER_MAIN, convert, checkout)
    if status != 0 or not os.path.exists(partial):
        kotlin_index.log_lines(lines)
        sys.exit(f"scip-java aggregate failed ({status}); the plugin's files are in {targetroot}")
    kotlin_index._legacy_ranges(partial)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    shutil.move(partial, out)
    if keep:
        log(f"kept {work}")
    else:
        shutil.rmtree(work)

    documents = scip.read_index(out)
    indexed = {doc.path for doc in documents}
    expected = {os.path.relpath(path, checkout) for path in sources}
    if indexed != expected:
        kotlin_index.log_lines(sorted(indexed ^ expected))
        sys.exit("the documents of the index are not the Java files compiled")
    occurrences = [occ for doc in documents for occ in doc.occurrences]
    definitions = [occ for occ in occurrences if occ.is_definition]
    return {
        "out": out,
        "javac": major,
        "plugin": PLUGIN,
        "scip_java": CONVERTER,
        "java_files": len(sources),
        "compile_seconds": round(seconds, 1),
        "documents": len(documents),
        "occurrences": len(occurrences),
        "definitions": len(definitions),
        "definitions_with_enclosing_range": sum(1 for occ in definitions if occ.enclosing is not None),
        "callable_symbols": len({occ.symbol for occ in occurrences if scip.is_callable(occ.symbol)}),
    }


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
