//! Find the inputs of an A2L run in a build folder.
//!
//! A build is an ELF file; the files named like it go with it. For `app.elf`
//! those are `app.map` or `app.elf.map`, `app.sym` or `app.sys` (an `nm -S`
//! listing), and `app.a2l`. Only the ELF is required. Extensions match in
//! either case.

use std::fs;
use std::path::{Path, PathBuf};

/// One ELF of a build folder and the files named like it.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildFiles {
    pub elf: PathBuf,
    pub map: Option<PathBuf>,
    pub sym: Option<PathBuf>,
    /// An existing A2L, whose descriptions, conversions and limits are kept.
    pub a2l: Option<PathBuf>,
    /// Where the A2L goes: `a2l` when it exists, else `<name>.a2l`.
    pub out: PathBuf,
}

/// Every build in `dir`, sorted by ELF name. Subfolders are not searched.
pub fn find_builds(dir: &Path) -> Result<Vec<BuildFiles>, String> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    let has_ext = |p: &Path, ext: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext));
    Ok(files
        .iter()
        .filter(|p| has_ext(p, "elf"))
        .map(|elf| {
            // `app.map` wins over `app.elf.map`, and earlier extensions win.
            let find = |exts: &[&str]| {
                [elf.file_stem(), elf.file_name()]
                    .into_iter()
                    .flat_map(|stem| exts.iter().map(move |ext| (stem, ext)))
                    .find_map(|(stem, ext)| {
                        files
                            .iter()
                            .find(|p| p.file_stem() == stem && has_ext(p, ext))
                            .cloned()
                    })
            };
            let a2l = find(&["a2l"]);
            BuildFiles {
                map: find(&["map"]),
                sym: find(&["sym", "sys"]),
                out: a2l.clone().unwrap_or_else(|| elf.with_extension("a2l")),
                a2l,
                elf: elf.clone(),
            }
        })
        .collect())
}

/// The build in `dir`, which must hold exactly one ELF.
pub fn find_build(dir: &Path) -> Result<BuildFiles, String> {
    let mut builds = find_builds(dir)?;
    match builds.len() {
        0 => Err(format!("no .elf file in {}", dir.display())),
        1 => Ok(builds.remove(0)),
        _ => {
            let names: Vec<String> = builds.iter().map(|b| b.elf.display().to_string()).collect();
            Err(format!(
                "several .elf files in {}: {}; pass --elf",
                dir.display(),
                names.join(", ")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder holding empty files of these names.
    fn folder(test: &str, names: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xcp-a2l-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for name in names {
            fs::write(dir.join(name), "").unwrap();
        }
        dir
    }

    #[test]
    fn takes_the_files_named_like_the_elf() {
        let dir = folder(
            "same-stem",
            &["app.elf", "app.map", "app.sym", "app.a2l", "other.map"],
        );
        let b = find_build(&dir).unwrap();
        assert_eq!(b.elf, dir.join("app.elf"));
        assert_eq!(b.map, Some(dir.join("app.map")));
        assert_eq!(b.sym, Some(dir.join("app.sym")));
        assert_eq!(b.a2l, Some(dir.join("app.a2l")));
        assert_eq!(b.out, dir.join("app.a2l"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn accepts_the_other_spellings() {
        let dir = folder("spellings", &["fw.v1.ELF", "fw.v1.ELF.map", "fw.v1.sys"]);
        let b = find_build(&dir).unwrap();
        assert_eq!(b.map, Some(dir.join("fw.v1.ELF.map")));
        assert_eq!(b.sym, Some(dir.join("fw.v1.sys")));
        assert_eq!(b.a2l, None);
        assert_eq!(b.out, dir.join("fw.v1.a2l"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_elf_is_required_and_other_names_are_left_alone() {
        let dir = folder("elf-only", &["app.elf", "bootloader.map"]);
        let b = find_build(&dir).unwrap();
        assert_eq!((b.map, b.sym, b.a2l), (None, None, None));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn none_or_several_elfs_are_errors_for_a_single_build() {
        let dir = folder("several", &["a.elf", "b.elf", "b.map"]);
        assert!(find_build(&dir).unwrap_err().contains("several .elf files"));
        let all = find_builds(&dir).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(
            (&all[0].map, &all[1].map),
            (&None, &Some(dir.join("b.map")))
        );
        fs::remove_dir_all(&dir).unwrap();
        let dir = folder("none", &["app.map"]);
        assert!(find_build(&dir).unwrap_err().contains("no .elf file"));
        fs::remove_dir_all(dir).unwrap();
    }
}
