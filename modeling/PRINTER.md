# Printer

Parts here are printed by a friend (hisbaan) on a Bambu Lab A1 Mini. Design
every printed part for that printer and these rules, which come from him.

| What          | Value                                              |
| ------------- | -------------------------------------------------- |
| Printer       | Bambu Lab A1 Mini, an open bed slinger             |
| Build volume  | 180 x 180 x 180 mm                                 |
| Usable volume | 170 x 170 x 175 mm, 5 mm kept for the brim         |
| Supports      | avoid; design overhangs and holes not to need them |

## Rules

1. **Fit the A1 Mini.** No part over 170 mm along either side of the bed. Split
   anything longer into pieces that bolt together.
2. **No force across the layer lines.** A print is weakest between layers.
   Choose each part's print orientation so the loads it carries (bolt clamping,
   a board's weight and leverage, cable tugs) run along its layers. Then shape
   the part for that orientation. Give each part's export view its print
   orientation, and say in a comment why.
3. **Avoid supports.** Flat faces down, overhangs at 45 degrees or less, slots
   and holes running vertically where possible, short bridges.

## How the parts here follow them

- `fin-mount.scad`: `print_volume` and `print_margin` assert that every part
  fits.
- **Foot:** prints flat, flange down and nut slots open upward, so it needs no
  supports. This is the one exception to rule 2: a tipping board bends the web
  across its layers where it meets the flange. Standing the foot on its end
  avoided that, but a 73 mm part on an 8 x 14 mm base was likelier to fail, and
  the load (a 40 g board, a cable tug) is far below what the layers hold.
- **Rails:** print flat. Bolts pull the nuts up into the top skin and the screw
  heads press the ears down, so both loads bend the rail within its layers. The
  nut channel is a short bridge, 5.4 mm wide.
