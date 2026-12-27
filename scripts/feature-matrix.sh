#!/usr/bin/env bash
# Checks that every publishable crate builds on its own (no workspace feature unification: what
# `cargo publish` verifies), warning-free, with its default features and with each game version
# alone; the facade and the client also with all their targets, without display names and
# without any version.
#
#   scripts/feature-matrix.sh                 # everything below
#   PACKAGES="ghast-ext" scripts/feature-matrix.sh   # only these crates
#
# Version features per crate (lower crates name 1.12 `v1_12`, as ghast-data does; ghast-auth has
# no version features; ghast-viewer draws 1.8.9 always, 26.1 with `v26_1`, 26.2 with `v26_2`,
# 26.3 with `v26_3` and 26.4 with `v26_4`).
set -euo pipefail
cd "$(dirname "$0")/.."
status=0
check() { # check <label> <cargo check args...>
  echo "== $1"
  shift
  if ! RUSTFLAGS="${RUSTFLAGS:-} -D warnings" cargo check -q "$@"; then
    status=1
  fi
}

# crate : version features : extra features for a single-version build : --all-targets for those
crates=(
  "ghast-protocol:v1_8 v1_12_2 v1_16_5 v26_1 v26_2 v26_3 v26_4::all"
  "ghast-data:v1_8 v1_12 v1_16_5 v26_1 v26_2 v26_3 v26_4::"
  "ghast-physics:v1_8 v1_12 v1_16_5 v26_1 v26_2 v26_3 v26_4::"
  "ghast-world:v1_8 v1_12 v1_16_5 v26_1 v26_2 v26_3 v26_4::"
  "ghast-entity:v1_8 v1_12 v1_16_5 v26_1 v26_2 v26_3 v26_4::all"
  "ghast-inventory:v1_8 v1_12 v1_16_5 v26_1 v26_2 v26_3 v26_4::all"
  "ghast-auth:::"
  "ghast-client:v1_8 v1_12_2 v1_16_5 v26_1 v26_2 v26_3 v26_4::all"
  "ghast-pathfinder:v1_8 v1_12_2 v1_16_5 v26_1 v26_2 v26_3 v26_4:client:all"
  "ghast-ext:v1_8 v1_12_2 v1_16_5 v26_1 v26_2 v26_3 v26_4:pathfinder:all"
  "ghast-viewer:v26_1 v26_2 v26_3 v26_4:download:all"
  "ghast-plugins:v1_8 v1_12_2 v1_16_5 v26_1 v26_2 v26_3 v26_4::all"
  "ghast:v1_8 v1_12_2 v1_16_5 v26_1 v26_2 v26_3 v26_4::all"
)
want() { [ -z "${PACKAGES:-}" ] || [[ " $PACKAGES " == *" $1 "* ]]; }

for spec in "${crates[@]}"; do
  IFS=: read -r pkg versions extra targets <<<"$spec"
  want "$pkg" || continue
  check "$pkg (default features, alone)" -p "$pkg"
  all=()
  [ "$targets" = all ] && all=(--all-targets)
  for v in $versions; do
    f=$v
    [ -n "$extra" ] && f="$extra,$v"
    check "$pkg --features $f (alone)" -p "$pkg" "${all[@]}" --no-default-features --features "$f"
  done
done

# The renderer's facts of ghast-data (off by default): no version, each one alone, with the tests.
if want ghast-data; then
  check "ghast-data --features render (no version)" -p ghast-data --no-default-features --features render
  for v in v1_8 v1_12 v1_16_5 v26_1 v26_2 v26_3 v26_4; do
    check "ghast-data --all-targets --features render,$v" \
      -p ghast-data --all-targets --no-default-features --features "render,$v"
  done
fi

if [ -z "${PACKAGES:-}" ]; then
  # Lean builds: no display names (all versions); no version at all (connects fail with
  # VersionNotEnabled; lookups answer "unknown").
  check "ghast --features v1_8,v1_12_2,v1_16_5,v26_1,v26_2,v26_3,v26_4 (no display-names)" \
    -p ghast --no-default-features --features v1_8,v1_12_2,v1_16_5,v26_1,v26_2,v26_3,v26_4
  check "ghast-client, ghast --no-default-features (no version)" \
    -p ghast-client -p ghast --no-default-features
  check "ghast-ext --no-default-features (no version)" -p ghast-ext --no-default-features
  check "ghast-plugins --no-default-features (no version)" -p ghast-plugins --no-default-features
  check "ghast-viewer --features plugin (1.8.9 only)" \
    -p ghast-viewer --no-default-features --features plugin
  check "ghast-pathfinder --features client (no version)" \
    -p ghast-pathfinder --no-default-features --features client
  # The facade's optional crates with one version each.
  for v in v1_8 v26_1 v26_2 v26_3 v26_4; do
    check "ghast --features $v,ext,pathfinder,viewer" \
      -p ghast --no-default-features --features "$v,ext,pathfinder,viewer"
  done
  for v in v1_8 v26_4; do
    check "ghast --features $v,plugins,pathfinder,viewer" \
      -p ghast --no-default-features --features "$v,plugins,pathfinder,viewer"
  done
  # The optional network features: alone on ghast-auth, with one legacy and one modern version
  # on the client (Microsoft accounts: on the facade, with the example), together on the facade.
  for f in dns-over-https microsoft; do
    check "ghast-auth --all-targets --features $f" -p ghast-auth --all-targets --features "$f"
  done
  for v in v1_8 v26_4; do
    check "ghast --all-targets --features $v,microsoft" \
      -p ghast --all-targets --no-default-features --features "$v,microsoft"
  done
  for v in v1_8 v26_4; do
    for f in resource-pack-download dns-over-https; do
      check "ghast-client --all-targets --features $v,$f" \
        -p ghast-client --all-targets --no-default-features --features "$v,$f"
    done
  done
  check "ghast --features v26_4,resource-pack-download,dns-over-https" \
    -p ghast --no-default-features --features v26_4,resource-pack-download,dns-over-https
  # The examples that need the optional crates (most examples need 1.8.9).
  check "ghast --all-targets --features v1_8,plugins,pathfinder,viewer" \
    -p ghast --all-targets --no-default-features --features v1_8,plugins,pathfinder,viewer
fi
exit $status
