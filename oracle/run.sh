#!/usr/bin/env bash
# One entry point for the oracle. Needs a JDK 17+ (JAVA_HOME or java on PATH).
#
#   oracle/run.sh                 fetch + remap (first run) + build + regenerate tests/golden/<mc>/
#   oracle/run.sh golden --out D  write the golden set into directory D instead (a relative D is
#                                 taken from the caller's directory)
#   oracle/run.sh verify          regenerate into a temp dir and compare content with tests/golden/<mc>/
#   oracle/run.sh selftest        generate twice in one JVM and compare (determinism)
#   oracle/run.sh render [--check]  write (or compare) the render facts and block keys of tests/golden/<mc>/
#   oracle/run.sh coverage        rewrite YARN_COVERAGE.md
#   oracle/run.sh decompile       decompile the Yarn-named jar into cache/<mc>/decompiled (local reading only)
#   oracle/run.sh fuzz --seed 7 --count 10000 --ticks 100 [--out FILE.jsonl.gz]
#   oracle/run.sh <any CLI args>  e.g. "scenarios --only ladder_climb --out /tmp/x.jsonl", "list", "help"
#
# Environment: GRADLE (default ./gradlew), MC (Minecraft version, default 1.8.9).
set -euo pipefail
caller=$PWD
cd "$(dirname "$0")"
# The JVM runs in oracle/: a relative `--out` path is made absolute from the caller's directory.
args=()
prev=
for a in "$@"; do
  if [ "$prev" = --out ] && [[ "$a" != /* ]]; then a="$caller/$a"; fi
  args+=("$a")
  prev=$a
done
set -- ${args[@]+"${args[@]}"}
GRADLE=${GRADLE:-./gradlew}
MC=${MC:-1.8.9}
cmd=${1:-golden}
# Golden directory: the version's own, or the row it is checked against (harness.label, e.g. 26.1.1 -> 26.1).
LABEL=$(sed -n 's/^harness.label=//p' "versions/$MC.properties" 2>/dev/null || true)
LABEL=${LABEL:-$MC}

case "$cmd" in
  coverage|decompile|prepareVanilla)
    exec "$GRADLE" -q -Pmc="$MC" "$cmd" ;;
  verify)
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    "$GRADLE" -q -Pmc="$MC" oracle --args="golden --out $tmp"
    "$GRADLE" -q -Pmc="$MC" oracle --args="compare $tmp $(cd .. && pwd)/tests/golden/$LABEL" ;;
  golden)
    # Extra arguments (e.g. --out DIR) are passed on; without --out the set goes to tests/golden/<mc>.
    exec "$GRADLE" -q -Pmc="$MC" oracle --args="$*" ;;
  render)
    # Not part of `golden`: light, ambient occlusion and face culling facts, and for the numeric-id
    # versions the blockstates keys. `render` writes tests/golden/<mc>/, `render --check` compares.
    out="$(cd .. && pwd)/tests/golden/$LABEL"
    if [ "${2:-}" = --check ]; then
      out=$(mktemp -d)
      trap 'rm -rf "$out"' EXIT
    fi
    "$GRADLE" -q -Pmc="$MC" oracle --args="render-facts --out $out/render_facts.jsonl.gz"
    case "$MC" in
      1.8.* | 1.12.*) "$GRADLE" -q -Pmc="$MC" oracle --args="block-keys --out $out/block_keys.jsonl.gz" ;;
    esac
    if [ "${2:-}" = --check ]; then
      "$GRADLE" -q -Pmc="$MC" oracle --args="compare $out $(cd .. && pwd)/tests/golden/$LABEL"
    fi ;;
  *)
    exec "$GRADLE" -q -Pmc="$MC" oracle --args="$*" ;;
esac
