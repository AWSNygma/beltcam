# beltcam command line

Every tool in the app is also a command. Each run checks its output against the selected table's working area and the machine limits; when a check finds an error the file is not written unless you add `--force`. Add `--json` for machine-readable output and `--settings job.json` to load every option at once (`--print-settings` shows the format).

Exit codes: 0 = OK, 1 = the job has errors, 2 = bad arguments or unreadable files.

## Examples

```sh
beltcam cut part.dxf -o part.gcode                          # outlines outside, holes inside
beltcam cut sign.svg --op laser --power 200 -o sign.gcode
beltcam cut tray.dxf --op pocket --tool 6 --depth 4 --step 1 -o tray.gcode
beltcam cut panel.dxf --layer-op Engrave=laser --layer-op Cut=outside --tabs -o panel.gcode
beltcam draw logo.png --fill --pen 10 -o logo.gcode --svg logo.svg
beltcam vcarve name.svg --bit-angle 60 --depth 4 -o name.gcode
beltcam vcarve photo.png --relief --depth 3 -o photo.gcode
beltcam adjust other.gcode --scale 0.5 --rotate -90 --auto-center -o other_re.gcode
beltcam check any.gcode --table-cfg table.cfg --table 2
beltcam params router --material plywood --bit 6.35 --flutes 2
beltcam table check table.cfg
```

## `beltcam`

```text
G-code for the Cubiio GORDIX (unofficial)

Usage: beltcam [OPTIONS] <COMMAND>

Commands:
  check   Check a G-code file: size, depth, time and problems
  cut     Router and laser cutting of DXF, SVG or bitmap outlines (Cut Converter)
  draw    Pen and laser drawing of a bitmap, SVG or DXF (Draw Converter)
  vcarve  V-carve outlines, or carve a grayscale relief of a bitmap (V-Carve & Relief)
  adjust  Scale, move, rotate, re-layer, re-feed and add tabs to G-code (G-code Adjuster)
  params  Router feeds and speeds, and the laser parameter table (Parameters Guide)
  table   Work with table.cfg (the machine's anchor-post measurements)
  help    Print this message or the help of the given subcommand(s)

Options:
      --json     Print the result (summary and diagnostics) as JSON
  -h, --help     Print help
  -V, --version  Print version
```

## `beltcam cut`

```text
Router and laser cutting of DXF, SVG or bitmap outlines (Cut Converter)

Usage: beltcam cut [OPTIONS] <INPUT>

Arguments:
  <INPUT>  DXF, SVG or bitmap (PNG, JPEG, WebP, BMP, GIF)

Options:
      --json  Print the result (summary and diagnostics) as JSON
  -h, --help  Print help

Operations:
      --op <OP>              Operation for every part (default auto: outer outlines outside, holes inside) [possible values: auto, laser, outside, inside, pocket, none]
      --layer-op <LAYER=OP>  Operation for one layer, e.g. --layer-op Engrave=laser (repeatable)
      --part <N=OP>          Operation for one part number, e.g. --part 3=pocket (repeatable; see --list-parts)
      --list-parts           Print the part list (number, kind, layer, size, nesting) and exit

Tool:
      --tool-diameter <MM>    Router bit diameter (mm). Default 6.35 [alias: --tool]
      --depth <MM>            Total cutting depth (mm). Default 3
      --step-down <MM>        Depth of each pass (mm). Default 1 [alias: --step]
      --feed <MM/MIN>         Cutting feed, also the laser speed (mm/min). Default 1000
      --plunge-feed <MM/MIN>  Plunge feed (mm/min). Default 300 [alias: --plunge]
      --overlap <FRACTION>    Pocket overlap as a fraction of the bit diameter (0.1-0.9). Default 0.5
      --tabs                  Leave holding tabs on router cuts
      --tab-width <MM>        Tab length (3-8 mm). Default 5
      --tab-height <MM>       Tab height above the cut bottom (2-6 mm). Default 3
      --power <S>             Laser power S for laser cuts (0 to --laser-max-s). Default 255
      --resolution <MM>       Smallest distance between toolpath points (mm, at least 0.1). Default 0.1

Job:
      --safe-z <MM>      Height for rapid moves above the material (mm). Default 2
      --laser-max-s <S>  Highest laser power allowed (0-255). Default 255
      --stay-down-links  Stay at depth between pocket paths over already-cleared material

Import:
      --threshold <0-255>    Bitmaps: pixels darker than this grey level (0-255) are ink. Default 128
      --tolerance <MM>       DXF/SVG: largest distance in mm between a curve and its polyline. Default 0.01
      --units <UNITS>        DXF: read the file in these units instead of its $INSUNITS [possible values: mm, cm, m, in, ft, pt, px]
      --no-join              Do not join open paths whose ends meet (e.g. a rectangle drawn as four lines)
      --join-tolerance <MM>  Ends closer than this (mm) are joined. Default 0.01

Placement:
      --width <MM>      Scale the drawing to this total width in mm (default: true size; bitmaps 100 mm)
      --scale <FACTOR>  Scale factor (1 = true size)
      --rotate <DEG>    Rotate counter-clockwise by this many degrees
      --mirror          Mirror left to right
      --center <X,Y>    Where the centre of the drawing goes (work coordinates, table centre = 0,0)
      --keep-position   Leave the drawing where the file puts it instead of centring it on the table

Machine:
      --table-cfg <FILE>         table.cfg with the machine's measurements. Default: GORDIX Studio's default tables
      --table <N>                Table number in table.cfg to check the job against (1-5) [default: 1]
      --material-thickness <MM>  Material thickness in mm; cuts below the material are reported

Output:
  -o, --output <FILE>         Output file ("-" for stdout). Default: GORDIX Studio's file name, in the current folder
      --force                 Write the file even when the checks find errors (the exit code is still 1)
      --settings <FILE.json>  Load settings from a JSON file (see --print-settings for the format). Flags override it
      --print-settings        Print the effective settings as JSON and exit without generating anything
```

## `beltcam draw`

```text
Pen and laser drawing of a bitmap, SVG or DXF (Draw Converter)

Usage: beltcam draw [OPTIONS] <INPUT>

Arguments:
  <INPUT>  Bitmap (PNG, JPEG, WebP, BMP, GIF), SVG or DXF

Options:
      --json  Print the result (summary and diagnostics) as JSON
  -h, --help  Print help

Output:
      --svg [<OUT.svg>]       Also write the drawing as SVG (default name: the G-code name with .svg)
  -o, --output <FILE>         Output file ("-" for stdout). Default: GORDIX Studio's file name, in the current folder
      --force                 Write the file even when the checks find errors (the exit code is still 1)
      --settings <FILE.json>  Load settings from a JSON file (see --print-settings for the format). Flags override it
      --print-settings        Print the effective settings as JSON and exit without generating anything

Tool:
      --pen <MM>         Use a pen in the GORDIX pen holder with this body diameter (0-13 mm); default laser
      --laser            Use the laser (the default)
      --feed <MM/MIN>    Drawing feed (mm/min). Default 1500
      --resolution <MM>  Segment length for curves and grayscale moves (mm). Default 1

Bitmap:
      --smoothing <0-6>         Bitmaps: smoothing 0 (raw) to 6. Default 3
      --noise <PX>              Bitmaps: drop outlines up to this long (px). Default 10
      --single-line             Bitmaps: draw thin strokes as one centreline
      --single-line-width <PX>  Widest stroke drawn as a centreline (1-1000 px). Default 12
      --image-width <MM>        Bitmaps: width on the table before --width (mm). Default 100

Fill:
      --fill               Hatch-fill closed shapes
      --fill-angle <DEG>   Hatch angle in degrees (0, 45, 90, 135 or any). Default 0
      --fill-spacing <MM>  Hatch line spacing (mm). Default 1
      --grayscale          Grayscale power hatch: laser power follows the image's grey level (bitmaps)
      --s-min <S>          Power for white in grayscale hatch (0-255). Default 0
      --s-max <S>          Power for black in grayscale hatch (0-255). Default 255
      --fill-none          Start with no shape filled (then --toggle the ones to fill)
      --toggle <X,Y>       Flip the fill of the innermost shape at X,Y (input mm; repeatable)
      --toggle-path <N>    Flip the fill of input path N (0-based, vector input; repeatable)

Travel:
      --no-optimize           Keep GORDIX Studio's path order (no pen-up travel optimisation)
      --merge-tolerance <MM>  Path ends closer than this are merged when optimising (mm). Default 0.05

Placement:
      --no-center       Keep the input's coordinates instead of centring the job on X0 Y0 (same as --keep-position)
      --width <MM>      Scale the drawing to this total width in mm (default: true size; bitmaps 100 mm)
      --scale <FACTOR>  Scale factor (1 = true size)
      --rotate <DEG>    Rotate counter-clockwise by this many degrees
      --mirror          Mirror left to right
      --center <X,Y>    Where the centre of the drawing goes (work coordinates, table centre = 0,0)
      --keep-position   Leave the drawing where the file puts it instead of centring it on the table

Import:
      --threshold <0-255>    Bitmaps: pixels darker than this grey level (0-255) are ink. Default 128
      --tolerance <MM>       DXF/SVG: largest distance in mm between a curve and its polyline. Default 0.01
      --units <UNITS>        DXF: read the file in these units instead of its $INSUNITS [possible values: mm, cm, m, in, ft, pt, px]
      --no-join              Do not join open paths whose ends meet (e.g. a rectangle drawn as four lines)
      --join-tolerance <MM>  Ends closer than this (mm) are joined. Default 0.01

Machine:
      --table-cfg <FILE>         table.cfg with the machine's measurements. Default: GORDIX Studio's default tables
      --table <N>                Table number in table.cfg to check the job against (1-5) [default: 1]
      --material-thickness <MM>  Material thickness in mm; cuts below the material are reported
```

## `beltcam vcarve`

```text
V-carve outlines, or carve a grayscale relief of a bitmap (V-Carve & Relief)

Usage: beltcam vcarve [OPTIONS] <INPUT>

Arguments:
  <INPUT>
          SVG, DXF or bitmap (traced, or a relief with --relief)

Options:
      --json
          Print the result (summary and diagnostics) as JSON

  -h, --help
          Print help (see a summary with '-h')

V-carve:
      --mode <MODE>
          normal (cavities), inverted (shapes) or line (follow the paths). Default normal

          Possible values:
          - normal:   Carve the cavities (even nesting levels) along the medial axis
          - inverted: Carve the shapes themselves (odd levels)
          - line:     Engrave every path at the fixed depth

      --flat-bottom
          Carve areas wider than the bit reaches with a flat bottom instead of refusing

      --smoothing <MM>
          Outline smoothing before the medial axis (GORDIX Studio's Simplification). Default 0.1

Tool:
      --tool <TOOL>
          Cutter: vbit, ball or flat. Default vbit
          
          [possible values: vbit, ball, flat]

      --diameter <MM>
          Cutter diameter (mm). Default 6
          
          [alias: --tool-diameter]

      --bit-angle <DEG>
          V-bit included angle (degrees). Default 90

      --depth <MM>
          Maximum depth (mm). Default 3

      --resolution <MM>
          Sampling step (mm). Default 0.2

      --feed <MM/MIN>
          Cutting feed (mm/min). Default 1000

      --plunge-feed <MM/MIN>
          Plunge feed (mm/min). Default 300
          
          [alias: --plunge]

      --safe-z <MM>
          Height for rapid moves (mm). Default 1

Relief:
      --relief
          Grayscale relief of a bitmap: depth from brightness

      --relief-mode <RELIEF_MODE>
          intaglio (black deepest) or relief (white deepest). Default intaglio

          Possible values:
          - intaglio: Black is cut deepest
          - relief:   White is cut deepest

      --stepover <MM>
          Distance between passes (mm). Default 1.8

      --pass-angle <DEG>
          Pass direction: 0 along X, 90 along Y, other values diagonal. Default 0

      --height <MM>
          Relief height on the material (mm). Default: keeps the image's aspect ratio

Import:
      --threshold <0-255>
          Bitmaps: pixels darker than this grey level (0-255) are ink. Default 128

      --tolerance <MM>
          DXF/SVG: largest distance in mm between a curve and its polyline. Default 0.01

      --units <UNITS>
          DXF: read the file in these units instead of its $INSUNITS
          
          [possible values: mm, cm, m, in, ft, pt, px]

      --no-join
          Do not join open paths whose ends meet (e.g. a rectangle drawn as four lines)

      --join-tolerance <MM>
          Ends closer than this (mm) are joined. Default 0.01

Placement:
      --width <MM>
          Scale the drawing to this total width in mm (default: true size; bitmaps 100 mm)

      --scale <FACTOR>
          Scale factor (1 = true size)

      --rotate <DEG>
          Rotate counter-clockwise by this many degrees

      --mirror
          Mirror left to right

      --center <X,Y>
          Where the centre of the drawing goes (work coordinates, table centre = 0,0)

      --keep-position
          Leave the drawing where the file puts it instead of centring it on the table

Machine:
      --table-cfg <FILE>
          table.cfg with the machine's measurements. Default: GORDIX Studio's default tables

      --table <N>
          Table number in table.cfg to check the job against (1-5)
          
          [default: 1]

      --material-thickness <MM>
          Material thickness in mm; cuts below the material are reported

Output:
  -o, --output <FILE>
          Output file ("-" for stdout). Default: GORDIX Studio's file name, in the current folder

      --force
          Write the file even when the checks find errors (the exit code is still 1)

      --settings <FILE.json>
          Load settings from a JSON file (see --print-settings for the format). Flags override it

      --print-settings
          Print the effective settings as JSON and exit without generating anything
```

## `beltcam adjust`

```text
Scale, move, rotate, re-layer, re-feed and add tabs to G-code (G-code Adjuster)

Usage: beltcam adjust [OPTIONS] <INPUT>

Arguments:
  <INPUT>  G-code file to adjust

Options:
      --json  Print the result (summary and diagnostics) as JSON
  -h, --help  Print help

Transform:
      --scale <FACTOR>    XY scale factor (Z and F are not scaled)
      --scale-y <FACTOR>  Separate Y scale (e.g. to correct belt stretch)
      --offset-x <MM>     X offset (mm), added after rotation and scale
      --offset-y <MM>     Y offset (mm)
      --rotate <DEG>      Rotation about the origin (degrees, counter-clockwise)
      --auto-center       Centre the cut on the origin (replaces the offsets)
      --resolution <MM>   Drop G0/G1 moves shorter than this (mm). Default 0.1

Depth and feed:
      --depth <MM>        Re-cut every contour to this total depth (mm). Layers default to the detected ones
      --layers <N>        Number of depth layers (1-1000). The depth defaults to the detected one
      --feed-xy <MM/MIN>  New XY feed (mm/min). The plunge feed defaults to the detected one
      --feed-z <MM/MIN>   New plunge (Z) feed (mm/min). The XY feed defaults to the detected one
      --retract <MM>      Every Z above 0 becomes this height (0.1-5 mm)

Tabs:
      --tabs             Add holding tabs at the final depth
      --tab-width <MM>   Tab length (3-8 mm). Default 5. Implies --tabs
      --tab-height <MM>  Tab height above the final depth (2-6 mm). Default 3. Implies --tabs

Arcs:
      --flatten-arcs        Write G2/G3 arcs as G1 segments
      --arc-tolerance <MM>  Largest deviation of flattened arcs (mm). Default 0.01

Machine:
      --tool-diameter <MM>       Router bit diameter for the working-area check (mm; 0 for laser and pen) [default: 6.35]
      --table-cfg <FILE>         table.cfg with the machine's measurements. Default: GORDIX Studio's default tables
      --table <N>                Table number in table.cfg to check the job against (1-5) [default: 1]
      --material-thickness <MM>  Material thickness in mm; cuts below the material are reported

Output:
  -o, --output <FILE>         Output file ("-" for stdout). Default: GORDIX Studio's file name, in the current folder
      --force                 Write the file even when the checks find errors (the exit code is still 1)
      --settings <FILE.json>  Load settings from a JSON file (see --print-settings for the format). Flags override it
      --print-settings        Print the effective settings as JSON and exit without generating anything
```

## `beltcam check`

```text
Check a G-code file: size, depth, time and problems

Usage: beltcam check [OPTIONS] <FILE>

Arguments:
  <FILE>  G-code file to check

Options:
      --tool-diameter <MM>  Router bit diameter in mm; cuts must keep the whole bit inside the working area. Use 0 for laser and pen files [default: 6.35]
      --json                Print the result (summary and diagnostics) as JSON
  -h, --help                Print help

Machine:
      --table-cfg <FILE>         table.cfg with the machine's measurements. Default: GORDIX Studio's default tables
      --table <N>                Table number in table.cfg to check the job against (1-5) [default: 1]
      --material-thickness <MM>  Material thickness in mm; cuts below the material are reported
```

## `beltcam params router`

```text
Feeds and speeds for a material and bit (the page's calculator)

Usage: beltcam params router [OPTIONS]

Options:
      --material <MATERIAL>  Material to cut [default: softwood] [possible values: softwood, plywood, hardwood, toolingboard, acrylic, doublecolor, aluminum]
      --bit <MM>             Bit diameter (mm). Default: the material's usual bit (6.35 for wood, 3.175 otherwise)
      --flutes <N>           Number of flutes (1-4). Default: the material's usual bit
      --cutter <CUTTER>      Cutter type. Default: the material's usual bit [possible values: upcut, downcut, straight]
      --lang <LANG>          Language of the text: en, zh (Traditional Chinese) or ja [default: en] [possible values: en, zh, ja]
      --json                 Print the result (summary and diagnostics) as JSON
  -h, --help                 Print help
```

## `beltcam params laser`

```text
The 10 W laser parameter table

Usage: beltcam params laser [OPTIONS]

Options:
      --cut          Only the cutting rows
      --engrave      Only the engraving and marking rows
      --lang <LANG>  Language of the text: en, zh (Traditional Chinese) or ja [default: en] [possible values: en, zh, ja]
      --json         Print the result (summary and diagnostics) as JSON
  -h, --help         Print help
```

## `beltcam table check`

```text
Check a table.cfg and print each table's working area

Usage: beltcam table check [OPTIONS] <FILE>

Arguments:
  <FILE>  Path to table.cfg

Options:
      --json  Print the result (summary and diagnostics) as JSON
  -h, --help  Print help
```

## `beltcam table defaults`

```text
Write GORDIX Studio's default table.cfg

Usage: beltcam table defaults [OPTIONS]

Options:
  -o, --output <OUTPUT>  Where to write it (prints to stdout when omitted)
      --json             Print the result (summary and diagnostics) as JSON
  -h, --help             Print help
```
