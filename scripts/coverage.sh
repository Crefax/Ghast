#!/usr/bin/env bash
# Line coverage of ghast-physics under every oracle replay: the committed golden vectors (all
# physics test binaries) and, when present, the large fuzz caches in the git-ignored oracle/cache/
# (`oracle/run.sh fuzz`). A line of physics code that no replay executes is not proven against
# vanilla. Needs cargo-llvm-cov (`cargo install cargo-llvm-cov`, checked with 0.9.1; it brings the
# instrumentation setup) and the llvm-tools-preview rustup component.
#
#   scripts/coverage.sh                        # build, replay everything, print the per-file table
#   FUZZ=0 scripts/coverage.sh                 # no fuzz_cache files (minutes instead of hours; the
#                                              # projectile and 1.12.2 mount cache replays still
#                                              # run when their caches exist, and skip otherwise)
#   VERSIONS="26.1 26.3" scripts/coverage.sh   # fuzz caches of these versions only
#   GAPS=1 scripts/coverage.sh                 # also list the uncovered line ranges per file
#   REPORT_ONLY=1 GAPS=1 scripts/coverage.sh   # report the last run's data again
#
# Environment:
#   COVERAGE_TARGET_DIR  build and profile data (default: target/llvm-cov-physics); a run starts by
#                        deleting the old profile data in it. The merged line data is left in
#                        $COVERAGE_TARGET_DIR/physics.lcov (for genhtml or an editor plugin).
#   CPUS                 CPU list for `taskset` (default: no pinning); everything runs under nice 19
#   CARGO_BUILD_JOBS     build jobs (cargo's default when unset)
#   THREADS              test threads and fuzz worker threads (default: 2)
#
# How it measures: the `replay` profile, but without LTO and with one codegen unit (under LTO
# llvm-cov drops hundreds of functions per binary as "mismatched data", which hid 10-15 % of the
# covered lines). Each test binary writes its own profile, which is reported against that binary
# alone; the per-line counts are then united across binaries. One merged `cargo llvm-cov report`
# is NOT used: generic and inline functions instantiated in several test binaries carry
# different hashes, and llvm-cov drops thousands of them from a merged report.
#
# The fuzz caches are replayed one file at a time (`GHAST_FUZZ=<file>`). Directories that other
# replays read are skipped there: fuzz-projectiles / fuzz-fishing (tests/projectiles_cache.rs),
# 1.12.2 fuzz-mounts and fuzz-mount-boards (tests/mounts_1_12_2.rs, run with --include-ignored),
# and the engine-only ones (fuzz-nonliving, fuzz-piston-entities, fuzz-mounts-wander: ghast-client's
# ignored replays, not measured here). The full cache of six versions (~25 GB compressed) took
# about 3 hours on two cores.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
export CARGO_TARGET_DIR="${COVERAGE_TARGET_DIR:-$ROOT/target/llvm-cov-physics}"
THREADS=${THREADS:-2}
FUZZ=${FUZZ:-1}
VERSIONS=${VERSIONS:-1.8.9 1.12.2 1.16.5 26.1 26.2 26.3}
PROFILE=replay
PROF=$CARGO_TARGET_DIR/physics-prof
LLVM_BIN="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin"
IGNORE='(ghast-data/|ghast-physics/(tests|benches|examples)/|/rustc/|\.cargo/registry)'
export CARGO_PROFILE_REPLAY_LTO=off CARGO_PROFILE_REPLAY_CODEGEN_UNITS=1

run() { # pinned and niced
  if [ -n "${CPUS:-}" ]; then taskset -c "$CPUS" nice -n 19 "$@"; else nice -n 19 "$@"; fi
}

# Instrumentation environment (RUSTC_WRAPPER and friends).
eval "$(cargo llvm-cov show-env --sh 2>/dev/null)"

# Union of the per-binary line data: lcov in, per-file table (and gaps) out.
report() {
  local lcovs=("$PROF"/*.lcov)
  [ -e "${lcovs[0]}" ] || { echo "no coverage data in $PROF" >&2; exit 1; }
  awk -v gaps="${GAPS:-0}" -v out="$CARGO_TARGET_DIR/physics.lcov" '
    /^SF:/ { f = substr($0, 4); sub(/.*crates\/ghast-physics\/src\//, "", f); files[f] = 1; next }
    /^DA:/ { split(substr($0, 4), a, ","); k = f SUBSEP a[1]; if (!(k in c) || a[2] > c[k]) c[k] = a[2] + 0 }
    END {
      for (k in c) { split(k, p, SUBSEP); tot[p[1]]++; if (c[k] > 0) cov[p[1]]++; if (p[2] > maxl[p[1]]) maxl[p[1]] = p[2] }
      n = 0
      for (g in files) { # insertion sort by name (POSIX awk has no asorti)
        for (j = ++n; j > 1 && names[j - 1] > g; j--) names[j] = names[j - 1]
        names[j] = g
      }
      printf "%-40s %7s %7s %8s\n", "file (crates/ghast-physics/src)", "lines", "covered", "cover"
      for (i = 1; i <= n; i++) {
        g = names[i]; T += tot[g]; C += cov[g]
        printf "%-40s %7d %7d %7.2f%%\n", g, tot[g], cov[g], tot[g] ? 100 * cov[g] / tot[g] : 100
        print "SF:" g > out
        run = ""
        for (l = 1; l <= maxl[g]; l++) {
          k = g SUBSEP l
          if (!(k in c)) continue
          print "DA:" l "," c[k] > out
          if (c[k] == 0) { if (s == "") s = l; e = l }
          else if (s != "") { run = run " " (s == e ? s : s "-" e); s = "" }
        }
        if (s != "") { run = run " " (s == e ? s : s "-" e); s = "" }
        print "end_of_record" > out
        if (gaps && run != "") missing[g] = run
      }
      printf "%-40s %7d %7d %7.2f%%\n", "TOTAL", T, C, T ? 100 * C / T : 100
      if (gaps) { print ""; print "uncovered lines:"; for (i = 1; i <= n; i++) if (names[i] in missing) print names[i] ":" missing[names[i]] }
    }' "${lcovs[@]}"
}

if [ -n "${REPORT_ONLY:-}" ]; then
  report
  exit
fi

rm -rf "$PROF"
mkdir -p "$PROF"
export LLVM_PROFILE_FILE="$PROF/build-%m.profraw" # build scripts and proc macros

echo "== build (instrumented, profile $PROFILE)"
mapfile -t bins < <(run cargo test --profile "$PROFILE" -p ghast-physics --features oracle-cache \
  --lib --tests --no-run --message-format=json |
  sed -n 's/.*"executable":"\([^"]*\)".*/\1/p')
[ ${#bins[@]} -gt 0 ] || { echo "no test binaries built" >&2; exit 1; }

status=0
ran=()
for b in "${bins[@]}"; do
  name=$(basename "$b")
  name=${name%-*}
  args=(--test-threads="$THREADS")
  case $name in
    family_26_2_on_26_1) continue ;; # an ignored cross-version check, not a replay of its own version
    mounts_1_12_2) args+=(--include-ignored) ;;
  esac
  # %m merges the runs of one binary into one file (the fuzz binary runs once per cache file)
  export LLVM_PROFILE_FILE="$PROF/$name-%m.profraw"
  if [ "$name" = fuzz_cache ]; then
    [ "$FUZZ" = 1 ] || continue
    for v in $VERSIONS; do
      for d in "$ROOT"/oracle/cache/"$v"/fuzz*; do
        [ -d "$d" ] || continue
        case "$v/$(basename "$d")" in
          */fuzz-in | */fuzz-piston-entities | */fuzz-mounts-wander | */fuzz-projectiles | \
            */fuzz-fishing | */fuzz-nonliving | 1.12.2/fuzz-mounts | 1.12.2/fuzz-mount-boards) continue ;;
        esac
        for f in "$d"/*.jsonl.gz; do
          [ -f "$f" ] || continue
          echo "== fuzz ${f#"$ROOT"/oracle/cache/}"
          GHAST_FUZZ=$f GHAST_FUZZ_THREADS=$THREADS run "$b" --test-threads=1 |
            grep -E '^test result' || status=1
        done
      done
    done
  else
    echo "== $name"
    run "$b" "${args[@]}" | grep -E '^test result' || status=1
  fi
  ran+=("$name:$b")
done

echo "== export"
for nb in "${ran[@]}"; do
  name=${nb%%:*}
  b=${nb#*:}
  compgen -G "$PROF/$name-*.profraw" > /dev/null || continue
  "$LLVM_BIN/llvm-profdata" merge -sparse "$PROF/$name"-*.profraw -o "$PROF/$name.profdata"
  "$LLVM_BIN/llvm-cov" export -format=lcov -instr-profile="$PROF/$name.profdata" \
    -ignore-filename-regex="$IGNORE" -object "$b" > "$PROF/$name.lcov"
done

echo "== report"
report
[ $status = 0 ] || echo "some replays failed: the coverage above is incomplete" >&2
exit $status
