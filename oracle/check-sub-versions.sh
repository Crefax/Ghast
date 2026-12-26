#!/usr/bin/env bash
# Re-checks every sub-version row against the row it is served by: for each
# versions/<mc>.properties with a `harness.label` (e.g. 1.16.3 -> 1.16.5), regenerates the
# golden set on that version's jar and compares it with tests/golden/<label>/ (content, file by
# file). Run it after changing a row's harness or regenerating its goldens. A release may name
# files that must differ (`harness.differs=a.jsonl.gz,b.jsonl.gz`, in name order; the properties
# file says why): exactly those have to, any other set of differences fails, and where
# tests/golden/<mc>/ has its own copy of such a file, the regenerated one must equal that.
#
#   oracle/check-sub-versions.sh            every sub-version
#   oracle/check-sub-versions.sh 1.16.3     only these
#
# Needs a Linux JDK 17+ (JAVA_HOME). Each version compiles its row's harness into the shared
# build directory, so the versions run one after another. Exit status 1 if any file differs.
set -uo pipefail
cd "$(dirname "$0")"
if [ $# -gt 0 ]; then
  versions=("$@")
else
  mapfile -t versions < <(grep -l '^harness.label=' versions/*.properties | sed 's#versions/##; s#\.properties$##' | sort -V)
fi
fail=0
for v in "${versions[@]}"; do
  label=$(sed -n 's/^harness.label=//p' "versions/$v.properties")
  differs=$(sed -n 's/^harness.differs=//p' "versions/$v.properties")
  log=$(mktemp)
  rc=0; MC=$v ./run.sh verify > "$log" 2>&1 || rc=$?
  same=$(grep -c '^same ' "$log")
  found=$(sed -nE 's/^DIFF [^ ]+ +//p' "$log" | paste -sd, -)
  # The DIFF lines carry the content hash of the regenerated file (decompressed): compare it with
  # the release's own golden.
  known=0; wrong=
  for f in ${differs//,/ }; do
    own=../tests/golden/$v/$f
    [ -f "$own" ] || continue
    if grep -qF "DIFF $(zcat -f "$own" | sha256sum | cut -d' ' -f1)  $f" "$log"; then
      known=$((known + 1))
    else
      wrong="$wrong $f"
    fi
  done
  if [ "$same" -gt 0 ] && [ "$found" = "$differs" ] && [ -z "$wrong" ] && { [ "$rc" = 0 ] || [ -n "$differs" ]; }; then
    echo "ok   $v = $label ($same files identical${differs:+; differ as expected: $differs, $known equal to tests/golden/$v})"
  else
    echo "FAIL $v vs $label:"
    [ -z "$wrong" ] || echo "not equal to tests/golden/$v:$wrong"
    grep -E '^DIFF |error:|Exception' "$log" | head -20
    fail=1
  fi
  rm -f "$log"
done
exit $fail
