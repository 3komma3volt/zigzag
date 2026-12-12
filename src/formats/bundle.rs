//! Export All Formats: one design as every machine file ZigZag writes, in a
//! folder or a `.zip` named after it, with a README saying which machines
//! read which file (what a seller of embroidery files puts in a listing).
//! Optionally the production worksheet and a preview picture go in too.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::{ExportOptions, MACHINE_FORMATS};
use crate::design::Design;

/// The machine files in a bundle, in the order the README lists them.
/// (Not PEN: it's the Skitch's Bluetooth stream, not a file anyone copies.)
pub const FORMATS: [&str; 6] = ["pes", "dst", "exp", "jef", "vp3", "pec"];

/// The formats a bundle will hold with the default export settings.
/// For a bundle already encoded, use [`formats_in`] instead.
pub fn formats_for(d: &Design) -> Vec<&'static str> {
    FORMATS.into_iter()
        .filter(|ext| super::holds_colors(d, ext))
        .filter(|ext| *ext != "pes" || super::pes::sections_fit(d))
        .collect()
}

/// Formats present in the finished bundle, in README order. A PES can
/// exceed its section limit even when its colors fit.
pub fn formats_in(files: &[(String, Vec<u8>)]) -> Vec<&'static str> {
    FORMATS.into_iter()
        .filter(|ext| files.iter().any(|(name, _)| name.rsplit_once('.').is_some_and(|(_, e)| e == *ext)))
        .collect()
}

/// Formats left out, for the status line and the command line.
pub fn omitted(formats: &[&str]) -> String {
    FORMATS.iter()
        .filter(|ext| !formats.contains(ext))
        .map(|ext| ext.to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join(", ")
}

/// What goes in besides the machine files and the README.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    /// The production worksheet, as [`super::worksheet::html`] makes it.
    pub worksheet_html: Option<String>,
    /// A picture of the sewn design, PNG.
    pub preview_png: Option<Vec<u8>>,
}

/// How a bundle's preview picture is drawn: the design alone on `fabric`,
/// with no hoop or jumps (the picture for a listing).
pub fn preview_options(fabric: [u8; 3]) -> super::preview::PreviewOptions {
    super::preview::PreviewOptions {
        hoop_mm: None,
        background: fabric,
        show_jumps: false,
        ..Default::default()
    }
}

/// The width of a bundle's preview picture, pixels.
pub const PREVIEW_PX: u32 = 1200;

/// A design's name made fit to name files with: what a file system or a
/// zip can't hold (`/`, `:`, control characters, …) made `-`, and
/// "design" for none.
pub fn file_stem(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let s = s.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if s.is_empty() {
        return "design".into();
    }
    unreserved(s)
}

/// `stem`, with a `_` after its first part when that's a Windows device
/// name (`CON.v2` → `CON_.v2`: Windows reads only up to the first dot).
pub(crate) fn unreserved(stem: &str) -> String {
    if !is_windows_reserved(stem) {
        return stem.into();
    }
    let at = stem.find('.').unwrap_or(stem.len());
    format!("{}_{}", &stem[..at], &stem[at..])
}

/// Windows device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`),
/// which cannot be used as file stems even with an extension.
pub(crate) fn is_windows_reserved(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// The worksheet's file name in a bundle of `stem`.
pub fn worksheet_name(stem: &str) -> String {
    format!("{stem} worksheet.html")
}

/// Every file of the bundle, as (file name, bytes): the machine files
/// ([`FORMATS`], with the EXP's `.inf` beside it), the extras, and
/// README.txt.
pub fn files(d: &Design, stem: &str, opt: &ExportOptions, extras: Extras) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    let formats: Vec<_> = FORMATS.into_iter().filter(|ext| super::holds_colors(d, ext)).collect();
    let encode = |ext| (ext, super::write_format_with(d, ext, opt));
    // Keep the README order regardless of completion order. Avoid thread
    // startup for small jobs and simultaneous command buffers for huge ones.
    let encoded = if (4096..=500_000).contains(&d.stitch_count()) {
        crate::design::in_parallel(formats, encode)
    } else {
        formats.into_iter().map(encode).collect()
    };
    for (ext, bytes) in encoded {
        let bytes = match bytes {
            Err(e) if e.is::<super::pes::TooManySections>() => continue,
            other => other?,
        };
        out.push((format!("{stem}.{ext}"), bytes));
        for (e, b) in super::companions(d, ext) {
            out.push((format!("{stem}.{e}"), b));
        }
    }
    let worksheet = extras.worksheet_html.is_some();
    let preview = extras.preview_png.is_some();
    if let Some(html) = extras.worksheet_html {
        out.push((worksheet_name(stem), html.into_bytes()));
    }
    if let Some(png) = extras.preview_png {
        out.push((format!("{stem}.png"), png));
    }
    let text = readme_for(d, stem, worksheet, preview, &formats_in(&out));
    out.push(("README.txt".into(), text.into_bytes()));
    Ok(out)
}

/// Which machines read which file: the machines named in
/// [`MACHINE_FORMATS`] ("PES (Brother, Baby Lock: …)").
fn machines(ext: &str) -> &'static str {
    MACHINE_FORMATS
        .iter()
        .find(|f| f.0 == ext)
        .and_then(|f| f.1.split_once('('))
        .map(|(_, m)| m.trim_end_matches(')'))
        .unwrap_or("")
}

/// The README of a bundle of `stem` with default export settings.
pub fn readme(d: &Design, stem: &str, worksheet: bool, preview: bool) -> String {
    readme_for(d, stem, worksheet, preview, &formats_for(d))
}

fn readme_for(d: &Design, stem: &str, worksheet: bool, preview: bool, formats: &[&str]) -> String {
    let title = format!("{stem}: machine embroidery files");
    let mut s = format!("{title}\n{}\n\n", "=".repeat(title.chars().count()));
    let b = d.bounds();
    let colors = d.blocks.len();
    if !b.is_empty() {
        s += &format!(
            "Size {:.1} x {:.1} mm, {} stitches, {} color{}.\n\n",
            b.width() / 10.0,
            b.height() / 10.0,
            d.stitch_count(),
            colors,
            if colors == 1 { "" } else { "s" }
        );
    }
    s += "Which file for your machine: use the one your machine reads, and\n\
          leave the others.\n\n";
    let names: Vec<String> = formats.iter().map(|e| format!("{stem}.{e}")).collect();
    let w = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
    for (ext, name) in formats.iter().zip(&names) {
        let pad = " ".repeat(w - name.chars().count());
        s += &format!("  {name}{pad}   {}\n", machines(ext));
        if *ext == "exp" {
            s += &format!("  {}   (with {stem}.inf beside it: the thread colors a Bernina reads)\n", " ".repeat(w));
        }
    }
    if !formats.contains(&"pec") {
        s += &format!(
            "\nThere's no PES or PEC: they hold {} colors at most, counting stops,\n\
             and this design has {colors}.\n",
            super::PEC_COLORS
        );
    } else if !formats.contains(&"pes") {
        s += "\nPES was omitted because the design exceeds 65,535 jump and stitch sections.\n";
    }
    if !formats.contains(&"vp3") {
        s += &format!(
            "\nVP3 was omitted because it holds at most {} color blocks including stops.\n",
            super::VP3_COLORS
        );
    }
    s += "\nDST holds no thread colors: the machine shows colors of its own,\n\
          so go by the ones listed below.\n";
    if colors > 0 {
        s += "\nThread colors, in the order they're sewn:\n\n";
        for (i, blk) in d.blocks.iter().enumerate() {
            let [r, g, b] = blk.color;
            s += &format!("  {:>2}. #{r:02X}{g:02X}{b:02X}\n", i + 1);
        }
    }
    if worksheet || preview {
        s += "\nAlso here:\n\n";
        if worksheet {
            s += &format!(
                "  {}\n      The production worksheet: each color stop, its thread and\n      stitches. Open it in a browser to print it, or save it as a PDF.\n",
                worksheet_name(stem)
            );
        }
        if preview {
            s += &format!("  {stem}.png\n      A picture of the sewn design.\n");
        }
    }
    s += "\nTo sew: copy the file to a USB stick (or the machine's own app or\n\
          cable), put it in the machine, and hoop the fabric with stabilizer.\n\n\
          Made with ZigZag, free embroidery digitizing: https://zigzag.diy\n";
    s
}

/// Is `path` to be a zip (it ends in `.zip`) rather than a folder?
pub fn is_zip(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// Write the bundle at `path`: a zip of `files` if it ends in `.zip`, else
/// a folder holding them (made if it isn't there). The paths written, and
/// those left as they were: an `.inf` already in the folder that isn't
/// ZigZag's own (BERNINA's software's, with the real thread names) is kept,
/// as a single EXP export keeps it.
pub fn write(path: &Path, files: &[(String, Vec<u8>)]) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    if is_zip(path) {
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        crate::safe_write::write(path, &zip(files))?;
        return Ok((vec![path.to_path_buf()], Vec::new()));
    }
    if path.is_file() {
        anyhow::bail!("{} is a file: name a folder, or a .zip", path.display());
    }
    // A folder can still contain an older version of a format omitted
    // this time. Refuse before replacing any file, including the README.
    // DST is always present and carries the exact (possibly dotted) stem.
    if path.is_dir()
        && let Some(stem) = files.iter().find_map(|(name, _)| name.strip_suffix(".dst"))
    {
        let formats = formats_in(files);
        for ext in FORMATS {
            if !formats.contains(&ext) {
                let old = path.join(format!("{stem}.{ext}"));
                anyhow::ensure!(
                    !old.try_exists()?,
                    "{} would be left over from an earlier export. Choose a new folder or a ZIP file.",
                    old.display()
                );
            }
        }
    }
    std::fs::create_dir_all(path)?;
    let (mut written, mut kept) = (Vec::new(), Vec::new());
    for (name, bytes) in files {
        let p = path.join(name);
        if name.ends_with(".inf") && super::keep_companion(&p)? {
            kept.push(p);
        } else {
            crate::safe_write::write(&p, bytes)?;
            written.push(p);
        }
    }
    Ok((written, kept))
}

/// The CRC-32 a zip checks its entries with (IEEE, reflected).
pub(crate) fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *e = c;
        }
        t
    });
    !data
        .iter()
        .fold(!0u32, |c, &b| table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8))
}

/// Now, as a zip's (MS-DOS) time and date, in UTC.
fn dos_now() -> (u16, u16) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days since 1970 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (yoe + era * 400 + i64::from(month <= 2)).clamp(1980, 2107);
    let time = (rest / 3600) << 11 | (rest % 3600 / 60) << 5 | (rest % 60) / 2;
    let date = (year - 1980) << 9 | month << 5 | day;
    (time as u16, date as u16)
}

/// A zip of `files` (deflated, or stored where that's no smaller), every
/// one at the top of it.
pub fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let (time, date) = dos_now();
    let mut out = Vec::new();
    let mut dir = Vec::new();
    for (name, data) in files {
        let crc = crc32(data);
        // PNGs are already deflate-compressed; store them directly instead of
        // running level-9 deflate only to discard the larger output.
        let already_packed = name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("png"));
        let packed = if already_packed {
            Vec::new()
        } else {
            miniz_oxide::deflate::compress_to_vec(data, 6)
        };
        let (method, body): (u16, &[u8]) = if !already_packed && packed.len() < data.len() {
            (8, &packed)
        } else {
            (0, data)
        };
        // (Bit 11: the name is UTF-8.)
        let flags: u16 = if name.is_ascii() { 0 } else { 1 << 11 };
        let offset = out.len() as u32;
        let common = |v: &mut Vec<u8>| {
            v.extend_from_slice(&20u16.to_le_bytes()); // version needed
            v.extend_from_slice(&flags.to_le_bytes());
            v.extend_from_slice(&method.to_le_bytes());
            v.extend_from_slice(&time.to_le_bytes());
            v.extend_from_slice(&date.to_le_bytes());
            v.extend_from_slice(&crc.to_le_bytes());
            v.extend_from_slice(&(body.len() as u32).to_le_bytes());
            v.extend_from_slice(&(data.len() as u32).to_le_bytes());
            v.extend_from_slice(&(name.len() as u16).to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes()); // extra
        };
        out.extend_from_slice(b"PK\x03\x04");
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(body);

        dir.extend_from_slice(b"PK\x01\x02");
        dir.extend_from_slice(&20u16.to_le_bytes()); // made by
        common(&mut dir);
        dir.extend_from_slice(&0u16.to_le_bytes()); // comment
        dir.extend_from_slice(&0u16.to_le_bytes()); // disk
        dir.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        dir.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        dir.extend_from_slice(&offset.to_le_bytes());
        dir.extend_from_slice(name.as_bytes());
    }
    let at = out.len() as u32;
    let n = files.len() as u16;
    out.extend_from_slice(&dir);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
    out.extend_from_slice(&at.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{Block, Run};
    use crate::geom::P;

    fn square() -> Design {
        let ring = |s: f64, color| Block {
            color,
            runs: vec![Run {
                pts: (0..=40)
                    .map(|i| {
                        let t = i as f64 / 10.0;
                        let (side, f) = ((t as usize).min(3), t.fract());
                        let at = [(0.0, 0.0), (s, 0.0), (s, s), (0.0, s)];
                        let (a, b) = (at[side], at[(side + 1) % 4]);
                        P::new(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
                    })
                    .collect(),
                trim_before: false,
            }],
        };
        Design {
            name: "Rose".into(),
            blocks: vec![ring(300.0, [200, 30, 60]), ring(200.0, [20, 120, 40])],
            ..Default::default()
        }
    }

    #[test]
    fn crc_is_the_zip_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn stems_are_fit_for_file_names() {
        assert_eq!(file_stem("Rose"), "Rose");
        assert_eq!(file_stem(" a/b:c "), "a-b-c");
        assert_eq!(file_stem("..."), "design");
        assert_eq!(file_stem(""), "design");
        assert_eq!(file_stem("Café Ünï"), "Café Ünï");
        assert_eq!(file_stem("CON"), "CON_");
        assert_eq!(file_stem("aux"), "aux_");
        assert_eq!(file_stem("LPT1"), "LPT1_");
        assert_eq!(file_stem("CON.v2"), "CON_.v2");
    }

    #[test]
    fn zip_stores_png_without_recompression() {
        let data = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0, 0, 0, 0, 0];
        let z = zip(&[("preview.png".into(), data.clone())]);
        // Compression method is at bytes 8..10 of the local file header (0 = stored).
        assert_eq!(u16::from_le_bytes([z[8], z[9]]), 0);
        let back = super::super::cse::unzip_all(&z).unwrap();
        assert_eq!(back, vec![("preview.png".into(), data)]);
    }

    /// Every machine file is there and opens again with the readers, with
    /// the design's stitches and colors; the README names each.
    fn check_files(files: &[(String, Vec<u8>)], d: &Design) {
        let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
        for ext in FORMATS {
            let name = format!("Rose.{ext}");
            let (_, bytes) = files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
            let read = super::super::read::read_stitch_file(bytes, ext).unwrap_or_else(|e| panic!("{name}: {e}"));
            let stitches: usize = read.blocks.iter().flat_map(|b| &b.runs).map(|r| r.len()).sum();
            assert!(stitches >= d.stitch_count() * 9 / 10, "{name}: {stitches} stitches of {}", d.stitch_count());
            if ext != "dst" {
                assert_eq!(read.blocks.len(), 2, "{name}: colors");
            }
        }
        assert!(names.contains(&"Rose.inf"), "{names:?}");
        let readme = &files.iter().find(|f| f.0 == "README.txt").unwrap().1;
        let readme = String::from_utf8_lossy(readme);
        for ext in FORMATS {
            assert!(readme.contains(&format!("Rose.{ext}")), "{readme}");
        }
        assert!(readme.contains("Janome") && readme.contains("Tajima") && readme.contains("Bernina"), "{readme}");
        assert!(readme.contains("#C81E3C"), "{readme}");
    }

    #[test]
    fn large_bundle_matches_individual_exports_in_order() {
        let mut d = square();
        d.blocks.resize(110, d.blocks[0].clone());
        let opt = ExportOptions::default();
        let bundle = files(&d, "Rose", &opt, Extras::default()).unwrap();
        let mut actual = bundle.iter();
        for ext in FORMATS {
            let bytes = super::super::write_format_with(&d, ext, &opt).unwrap();
            assert_eq!(actual.next(), Some(&(format!("Rose.{ext}"), bytes)));
            for (e, bytes) in super::super::companions(&d, ext) {
                assert_eq!(actual.next(), Some(&(format!("Rose.{e}"), bytes)));
            }
        }
        assert_eq!(actual.next().unwrap().0, "README.txt");
        assert!(actual.next().is_none());
    }

    #[test]
    fn too_many_colors_leaves_out_only_formats_that_cannot_hold_them() {
        let mut d = square();
        d.blocks.resize(256, d.blocks[0].clone());
        let first = files(&d, "Rose", &ExportOptions::default(), Extras::default()).unwrap();
        assert_eq!(omitted(&formats_in(&first)), "VP3");
        let readme = String::from_utf8_lossy(&first.last().unwrap().1);
        assert!(readme.contains("Rose.pes") && readme.contains("VP3 was omitted"));
        d.blocks.push(d.blocks[0].clone());
        let files = files(&d, "Rose", &ExportOptions::default(), Extras::default()).unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, ["Rose.dst", "Rose.exp", "Rose.inf", "Rose.jef", "README.txt"]);
        let readme = String::from_utf8_lossy(&files.last().unwrap().1).into_owned();
        assert!(!readme.contains("Rose.pes") && readme.contains("no PES or PEC"), "{readme}");
    }

    #[test]
    fn too_many_sections_omits_only_pes() {
        let mut d = square();
        d.blocks.truncate(1);
        d.blocks[0].runs = vec![Run {
            pts: vec![P::new(10.0, 20.0), P::new(25.0, 20.0)],
            trim_before: false,
        }; 32_768];
        assert!(super::super::write_format(&d, "pes").is_err());
        let files = files(&d, "Rose", &ExportOptions::default(), Extras::default()).unwrap();
        assert_eq!(omitted(&formats_in(&files)), "PES");
        assert_eq!(readme(&d, "Rose", false, false).as_bytes(), files.last().unwrap().1);
        let readme = String::from_utf8_lossy(&files.last().unwrap().1);
        assert!(readme.contains("Rose.pec") && readme.contains("65,535"));
    }

    #[test]
    fn an_omitted_format_cannot_leave_an_old_design_beside_the_new_one() {
        let mut d = square();
        let dir = std::env::temp_dir().join(format!("zigzag-omitted-{}", std::process::id()));
        let options = ExportOptions::default();
        let old = files(&d, "Rose.v2", &options, Extras::default()).unwrap();
        write(&dir, &old).unwrap();
        d.blocks.resize(257, d.blocks[0].clone());
        let new = files(&d, "Rose.v2", &options, Extras::default()).unwrap();
        let err = write(&dir, &new).unwrap_err();
        assert!(err.to_string().contains("Rose.v2.pes"));
        for (name, bytes) in &old {
            assert_eq!(&std::fs::read(dir.join(name)).unwrap(), bytes, "{name}");
        }
        let archive = dir.join("Rose.zip");
        write(&archive, &old).unwrap();
        write(&archive, &new).unwrap();
        let back = super::super::cse::unzip_all(&std::fs::read(archive).unwrap()).unwrap();
        assert_eq!(back, new);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_holds_every_file() {
        let d = square();
        let extras = Extras {
            worksheet_html: Some("<html></html>".into()),
            preview_png: Some(b"\x89PNG".to_vec()),
        };
        let files = files(&d, "Rose", &ExportOptions::default(), extras).unwrap();
        let dir = std::env::temp_dir().join(format!("zigzag-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (written, kept) = write(&dir.join("Rose"), &files).unwrap();
        assert!(kept.is_empty());
        assert_eq!(written.len(), files.len());
        let back: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(n, _)| (n.clone(), std::fs::read(dir.join("Rose").join(n)).unwrap()))
            .collect();
        check_files(&back, &d);
        assert!(back.iter().any(|f| f.0 == "Rose worksheet.html"));
        assert!(back.iter().any(|f| f.0 == "Rose.png"));
        let readme = String::from_utf8_lossy(&back.iter().find(|f| f.0 == "README.txt").unwrap().1).into_owned();
        assert!(readme.contains("Rose worksheet.html") && readme.contains("Rose.png"), "{readme}");

        // Again over it: Bernina's own .inf is left as it was.
        std::fs::write(dir.join("Rose/Rose.inf"), b"not ours").unwrap();
        let (_, kept) = write(&dir.join("Rose"), &files).unwrap();
        assert_eq!(kept, vec![dir.join("Rose/Rose.inf")]);
        assert_eq!(std::fs::read(dir.join("Rose/Rose.inf")).unwrap(), b"not ours");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_zip_holds_every_file() {
        let d = square();
        let files = files(&d, "Rose", &ExportOptions::default(), Extras::default()).unwrap();
        let dir = std::env::temp_dir().join(format!("zigzag-bundle-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("Rose.zip");
        let (written, _) = write(&path, &files).unwrap();
        assert_eq!(written, vec![path.clone()]);
        let back = super::super::cse::unzip_all(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            back.iter().map(|f| &f.0).collect::<Vec<_>>(),
            files.iter().map(|f| &f.0).collect::<Vec<_>>()
        );
        for ((n, a), (_, b)) in back.iter().zip(&files) {
            assert_eq!(a, b, "{n} unzipped differs");
        }
        check_files(&back, &d);
        // No worksheet or picture unless asked for.
        assert!(!back.iter().any(|f| f.0.ends_with(".html") || f.0.ends_with(".png")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
