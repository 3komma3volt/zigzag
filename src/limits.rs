//! Stitch limits: where the checks draw the line. How narrow a satin still
//! sews cleanly, how small a fill, how long a jump may be left uncut.
//! These depend on the person's machine, fabric and thread, not on the
//! design, so they're the person's (Settings › Checks), not the document's,
//! and none of them changes a stitch: they decide only what Issues says
//! (and what Fix Issues fixes).
//!
//! They're kept and shared as a small JSON file, the "stitch-limits"
//! format (`docs/stitch-limits.md`), so a shop can hand its limits to
//! whoever digitizes for it, and a design can be checked against them:
//! `zigzag check --limits shop.json design.svg`.

use serde_json::{Value, json};

/// What the `format` field of a limits file says.
pub const FORMAT: &str = "stitch-limits";
/// The version written. Files of later versions are read for what this one
/// knows.
pub const VERSION: u64 = 1;

/// The longest stitch when no machine says (mm): what a Tajima (DST)
/// record holds, the shortest of the common formats' but PES's.
pub const LONGEST_STITCH_MM: f64 = 12.1;

/// The limits the checks go by, mm unless said otherwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// A satin narrower than this on average is a line: Run sews it
    /// better. (And under it in places, it sews thin and ragged there.)
    /// 0: never said.
    pub narrowest_satin: f64,
    /// A satin wider than this, not split, has stitches loose enough to
    /// snag.
    pub widest_satin: f64,
    /// A fill smaller than this across is too small to fill.
    pub smallest_fill: f64,
    /// A fill narrower than this that would sew as a satin is better as
    /// one.
    pub narrowest_fill: f64,
    /// Letters (a fill in several small parts) shorter than this won't read
    /// as a fill.
    pub smallest_letters: f64,
    /// A hole or gap in a fill narrower than this closes up when sewn.
    pub narrowest_gap: f64,
    /// Room to leave between the design and the hoop's edge, for the
    /// presser foot.
    pub hoop_room: f64,
    /// A jump longer than this with no trim before it leaves thread loose.
    pub longest_jump: f64,
    /// A piece of thread between two cuts shorter than this is one a
    /// trimmer can miss.
    pub shortest_piece: f64,
    /// Thread over a square millimetre (mm of it) past this piles up: about
    /// four layers of satin.
    pub thickest_thread: f64,
    /// The longest stitch the machine sews as one. The machine's (its file
    /// format's), not the person's: in the studio it comes from the
    /// document's machine.
    pub longest_stitch: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            narrowest_satin: 1.0,
            widest_satin: 7.0,
            smallest_fill: 1.5,
            narrowest_fill: 2.5,
            smallest_letters: 4.0,
            narrowest_gap: 1.0,
            hoop_room: 3.0,
            longest_jump: LONGEST_STITCH_MM,
            shortest_piece: 2.0,
            thickest_thread: 20.0,
            longest_stitch: LONGEST_STITCH_MM,
        }
    }
}

/// One limit the person sets: its key in the file, its name, what it
/// means, the range it's kept to, and where it is in [`Limits`].
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    /// Its unit, when it isn't a length (lengths are shown in the person's
    /// units).
    pub unit: Option<&'static str>,
    pub range: std::ops::RangeInclusive<f64>,
    pub get: fn(&Limits) -> f64,
    pub set: fn(&mut Limits, f64),
}

macro_rules! field {
    ($key:ident, $label:expr, $help:expr, $unit:expr, $lo:expr, $hi:expr) => {
        Field {
            key: stringify!($key),
            label: $label,
            help: $help,
            unit: $unit,
            range: $lo..=$hi,
            get: |l| l.$key,
            set: |l, v| l.$key = v,
        }
    };
}

/// The limits the person sets, in the order Settings › Checks shows them,
/// grouped as it groups them.
pub const GROUPS: [(&str, &[Field]); 3] = [
    (
        "Shapes",
        &[
            field!(narrowest_satin, "Narrowest satin", "Satins narrower than this on average are better as Run, and under it in places they sew thin and ragged. How narrow a column still sews cleanly depends on your fabric and thread. 0 never warns.", None, 0.0, 3.0),
            field!(widest_satin, "Widest satin", "Satin stitches longer than this, not split, get loose and snag.", None, 3.0, 15.0),
            field!(smallest_fill, "Smallest fill", "Fills smaller than this across are too small to fill: Run or bigger.", None, 0.0, 10.0),
            field!(narrowest_fill, "Narrowest fill", "Fills narrower than this that could sew as a satin look cleaner as one.", None, 0.0, 10.0),
            field!(smallest_letters, "Smallest letters", "Lettering sewn as fill with letters shorter than this won't read: Satin, or taller.", None, 0.0, 15.0),
            field!(narrowest_gap, "Narrowest gap", "Holes and gaps in a fill narrower than this close up when sewn.", None, 0.0, 5.0),
        ],
    ),
    (
        "Thread",
        &[
            field!(longest_jump, "Longest jump", "Jumps longer than this with no trim before them leave thread lying loose.", None, 1.0, 50.0),
            field!(shortest_piece, "Shortest piece", "Thread between two cuts shorter than this is a piece a trimmer can miss.", None, 0.0, 20.0),
            field!(thickest_thread, "Thickest thread", "More thread than this over a square millimetre piles up: about four layers of satin at 20.", Some("mm/mm²"), 5.0, 60.0),
        ],
    ),
    (
        "Hoop",
        &[field!(hoop_room, "Room at edge", "Space to leave between the design and the hoop's edge, so the presser foot clears the frame.", None, 0.0, 20.0)],
    ),
];

/// What a limits file says of a machine: kept with the person's limits so
/// someone else can check a design against the whole setup. Each is
/// optional.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Machine {
    pub name: Option<String>,
    /// The file format it sews (`pes`, `dst`…).
    pub format: Option<String>,
    pub longest_stitch: Option<f64>,
    pub shortest_stitch: Option<f64>,
    /// The hoops it takes: each (width, height), mm.
    pub hoops: Vec<(f64, f64)>,
}

/// A limits file: a name, the limits, and the machine they go with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub name: Option<String>,
    pub limits: Limits,
    pub machine: Machine,
}

impl Limits {
    /// Every limit the person sets.
    pub fn fields() -> impl Iterator<Item = &'static Field> {
        GROUPS.iter().flat_map(|g| g.1.iter())
    }

    /// The limits that differ from the usual ones.
    pub fn changed(&self) -> usize {
        let usual = Limits::default();
        Limits::fields().filter(|f| (f.get)(self) != (f.get)(&usual)).count()
    }

    /// Those the person sets, by key, mm. (Not the machine's.)
    pub fn to_json(&self) -> Value {
        Value::Object(Limits::fields().map(|f| (f.key.to_string(), json!(round((f.get)(self))))).collect())
    }

    /// `v`'s limits over the usual ones: those it has, each kept to its
    /// range; anything else (a key this version doesn't know, a value
    /// that isn't a number) left as usual.
    pub fn from_json(v: &Value) -> Limits {
        let mut l = Limits::default();
        for f in Limits::fields() {
            if let Some(x) = v.get(f.key).and_then(Value::as_f64).filter(|x| x.is_finite()) {
                (f.set)(&mut l, x.clamp(*f.range.start(), *f.range.end()));
            }
        }
        l
    }
}

/// A value as it's written: to a hundredth of a millimetre.
fn round(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

impl File {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "format": FORMAT,
            "version": VERSION,
            "units": "mm",
            "limits": self.limits.to_json(),
        });
        if let Some(n) = &self.name {
            v["name"] = json!(n);
        }
        let m = &self.machine;
        let mut machine = serde_json::Map::new();
        if let Some(n) = &m.name {
            machine.insert("name".into(), json!(n));
        }
        if let Some(f) = &m.format {
            machine.insert("format".into(), json!(f));
        }
        if let Some(x) = m.longest_stitch {
            machine.insert("longest_stitch".into(), json!(round(x)));
        }
        if let Some(x) = m.shortest_stitch {
            machine.insert("shortest_stitch".into(), json!(round(x)));
        }
        if !m.hoops.is_empty() {
            machine.insert("hoops".into(), json!(m.hoops.iter().map(|h| [round(h.0), round(h.1)]).collect::<Vec<_>>()));
        }
        if !machine.is_empty() {
            v["machine"] = Value::Object(machine);
        }
        v
    }

    /// Read a limits file's text. An error for what isn't one (another
    /// kind of JSON, or a file in other units); what it has that this
    /// version doesn't know is passed over.
    pub fn parse(text: &str) -> Result<File, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
        if v["format"].as_str() != Some(FORMAT) {
            return Err(format!("not a stitch limits file (its \"format\" isn't \"{FORMAT}\")"));
        }
        if !v["units"].is_null() && v["units"].as_str() != Some("mm") {
            return Err("its units aren't mm".into());
        }
        let m = &v["machine"];
        let bounded = |x: &Value, max: f64| x.as_f64().filter(|x| x.is_finite() && *x > 0.0 && *x <= max);
        Ok(File {
            name: v["name"].as_str().map(str::to_string),
            limits: Limits::from_json(&v["limits"]),
            machine: Machine {
                name: m["name"].as_str().map(str::to_string),
                format: m["format"].as_str().map(str::to_string),
                longest_stitch: bounded(&m["longest_stitch"], 100.0),
                shortest_stitch: bounded(&m["shortest_stitch"], 10.0),
                hoops: m["hoops"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|h| Some((bounded(h.get(0)?, 2000.0)?, bounded(h.get(1)?, 2000.0)?)))
                    .collect(),
            },
        })
    }

    /// The limits to check by: the file's, with its machine's longest
    /// stitch where it says one.
    pub fn check_limits(&self) -> Limits {
        Limits {
            longest_stitch: self.machine.longest_stitch.unwrap_or(self.limits.longest_stitch),
            ..self.limits
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_reads_back_as_written() {
        let mut f = File {
            name: Some("Shop".into()),
            ..Default::default()
        };
        f.limits.narrowest_satin = 1.2;
        f.limits.hoop_room = 5.0;
        f.machine = Machine {
            name: Some("PE800".into()),
            format: Some("pes".into()),
            longest_stitch: Some(12.0),
            shortest_stitch: Some(0.3),
            hoops: vec![(100.0, 100.0), (130.0, 180.0)],
        };
        let text = serde_json::to_string_pretty(&f.to_json()).unwrap();
        let back = File::parse(&text).unwrap();
        // (The machine's longest stitch isn't among the limits written.)
        assert_eq!(back, f);
        assert_eq!(back.check_limits().longest_stitch, 12.0);
    }

    #[test]
    fn what_a_file_lacks_is_usual_and_what_is_odd_is_passed_over() {
        let f = File::parse(r#"{"format":"stitch-limits","version":7,"limits":{"narrowest_satin":9,"widest_satin":"wide","new_one":3}}"#).unwrap();
        assert_eq!(f.limits.narrowest_satin, 3.0, "kept to its range");
        assert_eq!(f.limits.widest_satin, 7.0);
        assert_eq!(f.limits.changed(), 1);
        assert!(File::parse(r#"{"format":"something-else"}"#).is_err());
        assert!(File::parse(r#"{"format":"stitch-limits","units":"in"}"#).is_err());
        assert!(File::parse("nope").is_err());
    }

    #[test]
    fn the_usual_limits_are_inside_their_ranges() {
        let l = Limits::default();
        for f in Limits::fields() {
            assert!(f.range.contains(&(f.get)(&l)), "{}", f.key);
        }
        assert_eq!(l.changed(), 0);
    }
}
