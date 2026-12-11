# Stitch limits files

A stitch limits file says where design checks draw the line: how narrow a satin may be, how small a fill, how long a jump may be left uncut. It also records the machine those limits go with. A shop can give its file to whoever digitizes for it. Anyone can then check a design against the file and know whether the design will sew within the shop's limits.

ZigZag reads and writes these files in **Settings › Checks** (Import… and Export…). The command line checks a design against one:

```bash
zigzag check --limits shop.json design.svg
```

`zigzag check` lists everything outside the limits. It exits with status 1 if anything is an error or a warning, and 0 if the design is within the limits. Add `--strict` to fail on notes too. `--limits` works with `convert` and `info` as well.

Limits only decide what the checks report. They never change a stitch.

## The file

Plain JSON, UTF-8. Every length is in millimetres.

```json
{
  "format": "stitch-limits",
  "version": 1,
  "name": "Northside Embroidery",
  "units": "mm",
  "limits": {
    "narrowest_satin": 1.2,
    "widest_satin": 7,
    "smallest_fill": 1.5,
    "narrowest_fill": 2.5,
    "smallest_letters": 4,
    "narrowest_gap": 1,
    "longest_jump": 12.1,
    "shortest_piece": 2,
    "thickest_thread": 20,
    "hoop_room": 5
  },
  "machine": {
    "name": "Brother PE800",
    "format": "pes",
    "longest_stitch": 12,
    "shortest_stitch": 0.3,
    "hoops": [[100, 100], [130, 180]]
  }
}
```

| Field | Required | Meaning |
|---|---|---|
| `format` | yes | Always `"stitch-limits"`. |
| `version` | no | The version the file was written in. This page describes version 1. |
| `name` | no | Whose limits these are. |
| `units` | no | `"mm"`, the only unit. A file in other units is refused rather than misread. |
| `limits` | no | The limits below. A limit that is missing takes its usual value. |
| `machine` | no | The machine the limits go with. Every field in it is optional. |

### Limits

| Key | Usual | Range | What it is reported as |
|---|---|---|---|
| `narrowest_satin` | 1 | 0–3 | A satin narrower than this on average is better as a run; under it in places, it sews thin and ragged there. 0 never reports it. |
| `widest_satin` | 7 | 3–15 | Satin stitches longer than this, not split, get loose and snag. |
| `smallest_fill` | 1.5 | 0–10 | A fill smaller than this across is too small to fill. |
| `narrowest_fill` | 2.5 | 0–10 | A fill narrower than this, which could sew as a satin, would look cleaner as one. |
| `smallest_letters` | 4 | 0–15 | Lettering sewn as a fill, with letters shorter than this, won't read. |
| `narrowest_gap` | 1 | 0–5 | A hole or gap in a fill narrower than this closes up when sewn. |
| `longest_jump` | 12.1 | 1–50 | A jump longer than this with no trim before it leaves thread lying loose. |
| `shortest_piece` | 2 | 0–20 | Thread between two cuts that is shorter than this is a piece a trimmer can miss. |
| `thickest_thread` | 20 | 5–60 | More than this much thread (mm of it over a square millimetre) piles up. One layer of satin is about 5. |
| `hoop_room` | 3 | 0–20 | Space to leave between the design and the hoop's edge, so the presser foot clears the frame. |

### Machine

| Key | Meaning |
|---|---|
| `name` | The machine's name. |
| `format` | The file format it sews (`pes`, `dst`, `exp`, `jef`, `vp3`…). |
| `longest_stitch` | The longest stitch it sews as one. A longer stitch is reported. Without it, 12.1 (what a DST file holds), or the design's machine's format. |
| `shortest_stitch` | The shortest stitch it sews. A shorter one is reported, because the machine would drop it. |
| `hoops` | The hoops it takes, each `[width, height]`. A design is checked in the smallest one it fits; if it fits none, it is reported as too big. |

## Reading a file

A reader should:

- refuse a file whose `format` isn't `"stitch-limits"`, or whose `units` isn't `"mm"`;
- treat a missing limit as its usual value, and bring a value outside its range to the nearest end of the range;
- ignore keys it doesn't know, so later versions can add limits without breaking earlier readers.
