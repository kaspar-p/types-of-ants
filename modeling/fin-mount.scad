// Le Potato fins on the motherboard risers of an OptiPlex 7010 SFF tray (optiplex-7010-sff/).
//
// Each board stands on its long edge (40-pin header down, power adapter up) and is bolted
// through its two bottom holes to a printed foot. The feet are bolted to two printed rails,
// which are screwed onto the case's motherboard risers. Only the risers touch the case, so the
// stamped floor underneath doesn't matter.
//
// World axes: X along the fins (port end toward -X), Y across the row, Z up from the case floor.
//
// Render a view or part:
//   openscad -D 'view="assembly"' -o assembly.png fin-mount.scad
//   openscad -D 'view="foot"' -o foot.stl fin-mount.scad
//   openscad -D 'view="rail_rear"' -o rail-rear.stl fin-mount.scad
// check.sh renders every collision check and fails if any part overlaps another.

include <le-potato.scad>

view = "assembly";

// Case: a Dell OptiPlex 7010 SFF, see optiplex-7010-sff/. X from the rear wall, Y from the left
// wall in IMG_0950. Every MEASURE is read from photos, not measured.
riser_h = 5;                                 // MEASURE: floor to the top of a stud, owner's eyeball
risers = [[45, 70], [45, 143], [118, 70], [118, 143]]; // MEASURE: stud centres [x, y], +-2 mm apart
riser_d = 6;
riser_screw_clear_d = 3.7;                   // MEASURE: fits 6-32 and M3, check the thread
riser_screw_head_d = 6.4;
riser_screw_head_h = 2.6;
// The ear holes are slots along Y, so the rails still reach studs that the photos put a few mm off.
riser_slot = 3;
// MEASURE: floor to the underside of the lid. The owner saw 10-15 mm above a board and adapter
// standing on the floor, so 86-91 mm.
lid_h = 88;
tray = [275, 275];                           // MEASURE: usable floor [x, y], +-5 mm

// Power adapter: board plus right-angle adapter is about 75 mm tall, measured on the hosts.
adapter_top = 76;
adapter_box = [[67, 55], [88, adapter_top]]; // board [x, y] corners
adapter_z = [-3, 7];                         // board z range
ethernet_plug_length = 30;                   // plug plus boot past the jack

// Printer: a Bambu Lab A1 Mini, see PRINTER.md. Parts keep 5 mm from each edge of the bed for
// the brim and purge.
print_volume = [180, 180, 180];
print_margin = 5;

// Fins
fin_count = 7;
fin_pitch = 25;
edge_gap = 0.5;                              // board edge above the rail top
lid_margin = 1;

// M2.5 hardware
m25_clear_d = 2.8;
m25_d = 2.5;
m25_nut_af = 5.0;
m25_nut_h = 2.0;
m25_head_d = 4.5;
m25_head_h = 2.5;
fit = 0.3;
board_bolt_length = 8;
rail_bolt_length = 6;

// Rail: a T-slot that M2.5 nuts slide along, so a fin can be bolted anywhere on it.
rail_w = 12;
rail_skin = 1.6;                             // over the nuts, which the bolts pull up into it
rail_floor = 1.2;                            // under the nuts, which only rest on it
channel_w = m25_nut_af + 0.4;
channel_h = m25_nut_h + 0.4;
rail_h = rail_floor + channel_h + rail_skin;
rail_slot_w = m25_clear_d + 0.1;
ear_r = riser_screw_head_d / 2 + 1.6;
ear_offset = rail_w / 2 + riser_screw_head_d / 2 + 0.5;
rail_end_margin = 2;

// Foot: bosses against the board's underside, a web holding the nuts, a flange on the rails.
boss_d = 5.5;
boss_h = 2.5;                                // clears the header pins, 1.8 mm under the board
web_t = 4.5;
web_above_hole = 4;
flange_t = 2.5;
flange_w = 7;
// Board x range of the foot. It stops short of x = 14.4, where the next fin's USB stacks hang
// 17.3 mm off its face, 1.3 mm above the board edge, right over this fin's flange.
foot_x = [15, 88];
flange_slot_x = [18, 85];

hole_y = le_potato_holes[0][1];
bottom_holes = [le_potato_holes[0][0], le_potato_holes[1][0]];

rail_top = riser_h + rail_h;
board_z = rail_top + edge_gap;               // world Z of the board's bottom edge
fin_top = board_z + adapter_top;
nut_slot_y = boss_h + (web_t - (m25_nut_h + fit)) / 2;
flange_slot_y = boss_h + web_t + flange_w / 2;
foot_y_max = boss_h + web_t + flange_w;
board_y_min = -17.31;                        // tallest part on the top side, the USB stacks

// The studs are further apart than a foot's slot is long, so each rail sits inside its pair of
// studs, its ears reaching out to them: the rear rail's toward -X, the front rail's toward +X.
riser_xs = [for (r = risers) r[0]];
rail_studs = [min(riser_xs), max(riser_xs)];
ear_dirs = [-1, 1];
rails = [for (i = [0 : 1]) rail_studs[i] - ear_dirs[i] * ear_offset];
// Centre the foot's slot over the rails, unless that leaves no room for the Ethernet plugs.
board_x = max((rails[0] + rails[1]) / 2 - (flange_slot_x[0] + flange_slot_x[1]) / 2, 3.4 + ethernet_plug_length + 1);
riser_ys = [for (r = risers) r[1]];
fin_y0 = (min(riser_ys) + max(riser_ys)) / 2 - (fin_count - 1) * fin_pitch / 2 - (board_y_min + foot_y_max) / 2;
fin_ys = [for (i = [0 : fin_count - 1]) fin_y0 + i * fin_pitch];
rail_y = [min(min(fin_ys) - 2, min(riser_ys) - riser_slot - ear_r), max(max(fin_ys) + foot_y_max, max(riser_ys) + riser_slot + ear_r)] + [-rail_end_margin, rail_end_margin];

assert(fin_top <= lid_h - lid_margin, str("fins are ", fin_top, " mm tall, the lid is at ", lid_h, " mm"));
assert(len([for (r = risers) if (r[0] == rail_studs[0] || r[0] == rail_studs[1]) r]) == len(risers), "expected the risers to form two rails, each pair sharing an x");
for (x = rails) assert(x >= board_x + flange_slot_x[0] && x <= board_x + flange_slot_x[1], str("rail at x = ", x, " is outside the foot's slot"));
assert(board_x - 3.4 - ethernet_plug_length >= 0, "the Ethernet plugs hit the rear wall");
assert(board_x + adapter_box[1][0] <= tray[0], "the power adapters hit the front wall");
assert(fin_ys[0] + board_y_min >= 0 && fin_ys[fin_count - 1] + foot_y_max <= tray[1], "the row is wider than the tray");
assert(rail_y[1] - rail_y[0] <= print_volume[0] - 2 * print_margin, str("rails are ", rail_y[1] - rail_y[0], " mm, too long for the print bed"));
assert(foot_x[1] - foot_x[0] <= print_volume[1] - 2 * print_margin, "the foot is too long for the print bed");
plate_gap = 5;
plate_feet = fin_count;                      // feet on the plate; 1 makes a trial kit
rail_print_w = rail_w / 2 + ear_offset + ear_r;
feet_per_column = floor((print_volume[1] - 2 * print_margin + plate_gap) / (foot_x[1] - foot_x[0] + plate_gap));
plate_w = 2 * (rail_print_w + plate_gap) + ceil(plate_feet / feet_per_column) * (foot_y_max + plate_gap) - plate_gap;
assert(plate_w <= print_volume[0] - 2 * print_margin, str("the plate is ", plate_w, " mm wide, too wide for the print bed"));
echo(str("fin top ", fin_top, " mm of ", lid_h, " mm, board edge at ", board_z, " mm, rails ", rail_y[1] - rail_y[0], " mm long"));

module hex_nut(af = m25_nut_af, h = m25_nut_h) {
  cylinder(d = af / cos(30), h = h, $fn = 6);
}

module bolt(length) {
  cylinder(d = m25_d, h = length, $fn = 24);
  translate([0, 0, -m25_head_h]) cylinder(d = m25_head_d, h = m25_head_h, $fn = 24);
}

// The board as it stands, in fin coordinates: underside on y = 0, top side toward -y.
module board_in_fin() {
  translate([board_x, 0, board_z]) rotate([90, 0, 0]) {
    le_potato();
    translate([adapter_box[0][0], adapter_box[0][1], adapter_z[0]])
      cube([adapter_box[1][0] - adapter_box[0][0], adapter_box[1][1] - adapter_box[0][1], adapter_z[1] - adapter_z[0]]);
    translate([-3.4 - ethernet_plug_length, 40, 2]) cube([ethernet_plug_length, 12, 11.8]);
  }
}

module foot() {
  difference() {
    union() {
      translate([board_x + foot_x[0], boss_h, rail_top])
        cube([foot_x[1] - foot_x[0], web_t, board_z + hole_y + web_above_hole - rail_top]);
      translate([board_x + foot_x[0], boss_h, rail_top])
        cube([foot_x[1] - foot_x[0], web_t + flange_w, flange_t]);
      for (x = bottom_holes) translate([board_x + x, 0, board_z + hole_y])
        rotate([-90, 0, 0]) cylinder(d = boss_d, h = boss_h + 0.01, $fn = 48);
    }
    for (x = bottom_holes) {
      translate([board_x + x, -1, board_z + hole_y]) rotate([-90, 0, 0]) cylinder(d = m25_clear_d, h = boss_h + web_t + 2, $fn = 24);
      // Nut slot open to the top of the web: drop the nut in, then bolt through the board. The
      // slot is as wide as the nut's flats so it can't spin, and the nut rests on a corner.
      nut_corner = m25_nut_af / cos(30) / 2;
      translate([board_x + x - (m25_nut_af + fit) / 2, nut_slot_y, board_z + hole_y - nut_corner - fit / 2])
        cube([m25_nut_af + fit, m25_nut_h + fit, web_above_hole + nut_corner + 1]);
    }
    hull() for (x = flange_slot_x) translate([board_x + x, flange_slot_y, rail_top - 1])
      cylinder(d = m25_clear_d, h = flange_t + 2, $fn = 24);
  }
}

// Board bolts go in from the board's top side into the nuts in the foot's web.
module board_bolts() {
  for (x = bottom_holes) translate([board_x + x, 0, board_z + hole_y])
    rotate([90, 0, 0]) translate([0, 0, le_potato_pcb_thickness]) rotate([180, 0, 0]) bolt(board_bolt_length);
}

module board_nuts() {
  for (x = bottom_holes) translate([board_x + x, nut_slot_y + fit / 2, board_z + hole_y])
    rotate([-90, 0, 0]) rotate([0, 0, 30]) hex_nut();
}

module board_hardware() {
  board_bolts();
  board_nuts();
}

// Rail bolts go down through the flange slot into nuts in the rail's channel.
module rail_bolts() {
  for (x = rails) translate([x, flange_slot_y, rail_top + flange_t]) rotate([180, 0, 0]) bolt(rail_bolt_length);
}

module rail_nuts() {
  for (x = rails) translate([x, flange_slot_y, rail_top - rail_skin - m25_nut_h]) rotate([0, 0, 30]) hex_nut();
}

module rail_hardware() {
  rail_bolts();
  rail_nuts();
}

module adapter_in_fin() {
  translate([board_x, 0, board_z]) rotate([90, 0, 0])
    translate([adapter_box[0][0], adapter_box[0][1], adapter_z[0]])
    cube([adapter_box[1][0] - adapter_box[0][0], adapter_box[1][1] - adapter_box[0][1], adapter_z[1] - adapter_z[0]]);
}

module board_only_in_fin() {
  translate([board_x, 0, board_z]) rotate([90, 0, 0]) le_potato();
}

module rails_near_fin(i) {
  for (j = [0 : 1]) intersection() { rail(j); translate([0, fin_ys[i] - 25, 0]) cube([tray[0], 50, 50]); }
}

module fin_parts() {
  foot();
  board_hardware();
  rail_hardware();
}

module fin() {
  board_in_fin();
  fin_parts();
}

// Rail i of rails, with an ear over each of its studs.
module rail(i) {
  x = rails[i];
  ear_x = rail_studs[i];
  ear_ys = [for (r = risers) if (r[0] == ear_x) r[1]];
  difference() {
    union() {
      translate([x - rail_w / 2, rail_y[0], riser_h]) cube([rail_w, rail_y[1] - rail_y[0], rail_h]);
      for (y = ear_ys) hull() {
        translate([x - rail_w / 2, y - riser_slot - ear_r, riser_h]) cube([rail_w, 2 * (riser_slot + ear_r), rail_h]);
        for (dy = [-riser_slot, riser_slot]) translate([ear_x, y + dy, riser_h]) cylinder(r = ear_r, h = rail_h, $fn = 48);
      }
    }
    translate([x - channel_w / 2, rail_y[0] - 1, riser_h + rail_floor]) cube([channel_w, rail_y[1] - rail_y[0] + 2, channel_h]);
    translate([x - rail_slot_w / 2, rail_y[0] - 1, riser_h + rail_floor + channel_h - 0.01]) cube([rail_slot_w, rail_y[1] - rail_y[0] + 2, rail_skin + 1]);
    for (y = ear_ys) {
      hull() for (dy = [-riser_slot, riser_slot]) translate([ear_x, y + dy, riser_h - 1]) cylinder(d = riser_screw_clear_d, h = rail_h + 2, $fn = 24);
      hull() for (dy = [-riser_slot, riser_slot]) translate([ear_x, y + dy, rail_top - riser_screw_head_h]) cylinder(d = riser_screw_head_d + 0.4, h = riser_screw_head_h + 1, $fn = 32);
    }
  }
}

module risers() {
  for (r = risers) translate([r[0], r[1], 0]) cylinder(d = riser_d, h = riser_h, $fn = 32);
}

// Each printed part in its print orientation, its corner nearest the origin at the origin.
// The foot prints flange down, as it sits on the rails, turned to run along Y beside them.
module print_foot() {
  translate([foot_y_max, 0, 0]) rotate([0, 0, 90]) translate([-board_x - foot_x[0], 0, -rail_top]) foot();
}

module print_rail(i) {
  translate([i == 0 ? ear_r - rail_studs[0] : rail_w / 2 - rails[1], -rail_y[0], -riser_h]) rail(i);
}

// One plate with both rails and plate_feet feet. With -D plate_feet=1 it's a trial kit: the full
// rails and one foot, to try one board before printing the rest.
module plate() {
  plate_rails();
  plate_feet();
}

module plate_rails() {
  for (i = [0 : 1]) translate([i * (rail_print_w + plate_gap), 0, 0]) print_rail(i);
}

module plate_feet() {
  for (i = [0 : plate_feet - 1])
    translate([2 * (rail_print_w + plate_gap) + floor(i / feet_per_column) * (foot_y_max + plate_gap), (i % feet_per_column) * (foot_x[1] - foot_x[0] + plate_gap), 0])
      print_foot();
}

module at_fin(i) {
  translate([0, fin_ys[i], 0]) children();
}

module assembly() {
  color("#9aa39e") translate([0, 0, -1]) cube([tray[0], tray[1], 1]);
  color("#9aa39e") risers();
  color("#e0702a") for (i = [0 : 1]) rail(i);
  for (i = [0 : fin_count - 1]) at_fin(i) {
    color("#f2f2ea") translate([board_x, 0, board_z]) rotate([90, 0, 0]) le_potato();
    color("#2f6fb3") translate([board_x, 0, board_z]) rotate([90, 0, 0])
      translate([adapter_box[0][0], adapter_box[0][1], adapter_z[0]])
      cube([adapter_box[1][0] - adapter_box[0][0], adapter_box[1][1] - adapter_box[0][1], adapter_z[1] - adapter_z[0]]);
    color("#f6a86b") foot();
    color("#555") board_hardware();
    color("#555") rail_hardware();
  }
}

// Each check is an intersection that must come out empty.
if (view == "assembly") assembly();
else if (view == "fin") { color("#e0702a") for (i = [0 : 1]) intersection() { rail(i); translate([0, fin_ys[0] - 25, 0]) cube([tray[0], 50, 50]); } at_fin(0) { color("#f2f2ea") translate([board_x, 0, board_z]) rotate([90, 0, 0]) le_potato(); color("#f6a86b") foot(); color("#555") { board_hardware(); rail_hardware(); } } }
else if (view == "board") le_potato();
// One STL per kind of part, in assembly position, for a 3D viewer: row_* for all fins, fin_* for the first.
else if (view == "row_boards") for (i = [0 : fin_count - 1]) at_fin(i) board_only_in_fin();
else if (view == "row_adapters") for (i = [0 : fin_count - 1]) at_fin(i) adapter_in_fin();
else if (view == "row_feet") for (i = [0 : fin_count - 1]) at_fin(i) foot();
else if (view == "row_hardware") for (i = [0 : fin_count - 1]) at_fin(i) { board_hardware(); rail_hardware(); }
else if (view == "row_rails") for (i = [0 : 1]) rail(i);
else if (view == "row_risers") risers();
else if (view == "fin_board") at_fin(0) board_only_in_fin();
else if (view == "fin_adapter") at_fin(0) adapter_in_fin();
else if (view == "fin_foot") at_fin(0) foot();
else if (view == "fin_board_bolts") at_fin(0) board_bolts();
else if (view == "fin_board_nuts") at_fin(0) board_nuts();
else if (view == "fin_rail_bolts") at_fin(0) rail_bolts();
else if (view == "fin_rail_nuts") at_fin(0) rail_nuts();
else if (view == "fin_rails") rails_near_fin(0);
// The foot prints flat, flange down, nut slots open upward. A tipping board bends the web across
// its layers at the flange, which a 40 g board's leverage and a cable tug don't come close to
// breaking; standing it on end to avoid that made the print likelier to fail.
else if (view == "foot") translate([-board_x - foot_x[0], 0, -rail_top]) foot();
else if (view == "rail_rear") print_rail(0);
else if (view == "rail_front") print_rail(1);
else if (view == "plate") plate();
else if (view == "plate_rails") plate_rails();
else if (view == "plate_feet") plate_feet();
else if (view == "check_board_foot") intersection() { board_in_fin(); foot(); }
else if (view == "check_board_hardware") intersection() { board_in_fin(); union() { board_hardware(); rail_hardware(); } }
else if (view == "check_foot_hardware") intersection() { foot(); union() { board_hardware(); rail_hardware(); } }
else if (view == "check_neighbours") intersection() { at_fin(0) fin(); at_fin(1) fin(); }
else if (view == "check_rails_fins") intersection() { for (i = [0 : 1]) rail(i); for (i = [0 : fin_count - 1]) at_fin(i) union() { board_in_fin(); foot(); board_hardware(); } }
else if (view == "check_rails_hardware") intersection() { for (i = [0 : 1]) rail(i); for (i = [0 : fin_count - 1]) at_fin(i) rail_hardware(); }
else if (view == "check_risers") intersection() { risers(); union() { for (i = [0 : 1]) rail(i); for (i = [0 : fin_count - 1]) at_fin(i) fin(); } }
else assert(false, str("unknown view ", view));
