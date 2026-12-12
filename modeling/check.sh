#!/bin/bash

#
# Check that the Le Potato fin mount fits, run from anywhere:
#
#   modeling/check.sh
#   modeling/check.sh -D lid_h=90
#
# Every check renders the intersection of two groups of parts in fin-mount.scad and measures its
# volume. Parts that only touch (a foot resting on a rail) intersect in a flat sheet with no
# volume, so anything over 0.01 mm^3 is an overlap. fin-mount.scad's assertions (height under the
# lid, rails inside the foot's slot, row inside the tray) run on every render. Extra arguments go
# to openscad, to try other measurements.
#

set -euo pipefail

modeling_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
out_dir="$(mktemp -d)"
trap 'rm -rf "$out_dir"' EXIT

checks=(
  check_board_foot
  check_board_hardware
  check_foot_hardware
  check_neighbours
  check_rails_fins
  check_rails_hardware
  check_risers
)

failures=0
for check in "${checks[@]}"; do
  output="$(openscad --backend=manifold "$@" -D "view=\"$check\"" -o "$out_dir/$check.stl" "$modeling_dir/fin-mount.scad" 2>&1 || true)"

  if grep -q "ERROR" <<< "$output"; then
    echo "FAIL  $check"
    grep "ERROR" <<< "$output" | sed 's/^/        /'
    failures=$((failures + 1))
  elif grep -q "Current top level object is empty" <<< "$output"; then
    echo "PASS  $check"
  else
    # Volume of the closed mesh from its triangles (divergence theorem), plus its bounding box.
    overlap="$(awk '
      $1 == "vertex" {
        n++; x[n] = $2; y[n] = $3; z[n] = $4
        for (i = 2; i <= 4; i++) { if (!(i in lo) || $i < lo[i]) lo[i] = $i; if (!(i in hi) || $i > hi[i]) hi[i] = $i }
        if (n == 3) {
          v += x[1] * (y[2] * z[3] - z[2] * y[3]) - y[1] * (x[2] * z[3] - z[2] * x[3]) + z[1] * (x[2] * y[3] - y[2] * x[3])
          n = 0
        }
      }
      END { v = v / 6; if (v < 0) v = -v; printf "%.3f %.1f..%.1f %.1f..%.1f %.1f..%.1f", v, lo[2], hi[2], lo[3], hi[3], lo[4], hi[4] }
    ' "$out_dir/$check.stl")"
    read -r volume x_range y_range z_range <<< "$overlap"
    if awk -v v="$volume" 'BEGIN { exit !(v <= 0.01) }'; then
      echo "PASS  $check (touching only)"
    else
      echo "FAIL  $check: ${volume} mm^3 overlap at x $x_range, y $y_range, z $z_range"
      failures=$((failures + 1))
    fi
  fi
done

grep "ECHO" <<< "$output" | sed 's/^ECHO: //; s/"//g'
exit $((failures > 0))
