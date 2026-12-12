# Dell OptiPlex 7010 SFF chassis

The case the Le Potato fins go into: an empty "Genuine Dell OptiPlex 7010 SFF
desktop empty chassis case w/ side panel", Dell part GGKWX, bought used on eBay
(Honeybee Technologies). The motherboard that came out of it is Dell's own small
form factor board, not ATX or micro-ATX, so the mounting points are Dell's
layout and no standard template applies.

## Dimensions

| What                        | Value                           | Source                                        |
| --------------------------- | ------------------------------- | --------------------------------------------- |
| Outside, H x W x D          | 290 x 92.6 x 312 mm             | Dell guidebook, page 19                       |
| Usable floor, rear to front | about 275 mm                    | photos, +-5 mm                                |
| Usable floor, side to side  | about 275 mm                    | photos, +-5 mm                                |
| Threaded studs              | 4, in a square about 73 x 73 mm | photos, +-2 mm (0950 gives 72, 0952 gives 75) |
| Studs from the rear wall    | about 45 and 118 mm             | photos, +-5 mm                                |
| Studs from the left wall    | about 70 and 145 mm             | photos, +-5 mm                                |
| Stud height above the floor | about 5 mm                      | owner's eyeball; measure                      |
| Stud thread                 | unknown, Dell usually uses 6-32 | try one of the case's screws                  |
| Floor ribs                  | raised beads, height unknown    | measure                                       |
| Floor to underside of lid   | unknown, under 91 mm            | the 92.6 mm width less two panels; measure    |

Distances come from the steel ruler in the top-down photos, so they carry the
camera's tilt. Check the ones `fin-mount.scad` depends on (marked `MEASURE`
there) with a ruler before printing rails.

## Orientation

The photos are taken from above with the case lying on its side panel, which
becomes the floor. In `photos/IMG_0950.jpg` the front (black bezel) is at the
top and the rear (expansion slot latches and the thumbscrew tab) at the bottom.
The cover release latch (black, blue tab) sticks out on the right, which is the
top of the PC standing up.

`floor-studs.jpg` is `IMG_0950` cropped to the floor with the four studs marked.
These are short pressed-in threaded studs; the square stamped pads (three in a
row near the front, more along the rear) are the board's other mount points,
raised and on a different layout.

The lid (`IMG_0958`) has a sheet metal box riveted to its inside, about 100 x
110 mm near one corner, which hangs into the case. Whatever stands under it gets
less height than the rest.

## Photos

- `IMG_0936`-`IMG_0938`: the first look, and a Le Potato held in for scale.
- `IMG_0950`-`IMG_0957`: top down, the ruler along each edge and across the
  floor.
- `IMG_0958`: the inside of the lid.

## Dell's documents

- `docs/optiplex-7010-technical-guidebook.pdf`: Dell's OptiPlex 7010 Technical
  Guidebook, version 1.2. Page 19 has the chassis dimensions and the maximum
  card sizes for each form factor (MT, DT, SFF, USFF). From
  https://i.dell.com/sites/doccontent/shared-content/data-sheets/en/Documents/OptiPlex_7010_Technical_Guidebook.pdf
- `docs/optiplex-7010-technical-specifications.pdf`: a two-page spec sheet, a
  copy hosted by a reseller, which agrees with the guidebook's dimensions. From
  https://cdn.shopify.com/s/files/1/1167/3148/files/Dell_OptiPlex-7010-Technical_Specifications.pdf
