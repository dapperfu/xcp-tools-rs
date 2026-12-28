//! Puts the tools into the program. `XCP_GUI_BUNDLE` names a folder with their
//! executables and the A2L files of the demo servers (`make gui` fills it);
//! without it nothing is bundled, and the GUI looks for the tools on disk.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

const TOOLS: [&str; 4] = ["xcp-a2l", "xcp-client", "xcp_demo_c", "xcp-demo-rust"];
const DATA: [&str; 2] = ["xcp_demo_c.a2l", "xcp-demo-rust.a2l"];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=XCP_GUI_BUNDLE");
    let mut files = String::new();
    // FNV-1a over names and contents: tells one bundle from another.
    let mut id = 0xcbf2_9ce4_8422_2325_u64;
    if let Some(dir) = env::var_os("XCP_GUI_BUNDLE").map(PathBuf::from) {
        let suffix = if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            ".exe"
        } else {
            ""
        };
        let names = TOOLS.iter().map(|t| format!("{t}{suffix}"));
        for name in names.chain(DATA.map(String::from)) {
            let path = dir.join(&name);
            println!("cargo::rerun-if-changed={}", path.display());
            let data = fs::read(&path)
                .unwrap_or_else(|e| panic!("XCP_GUI_BUNDLE: {}: {e}", path.display()));
            for b in name.bytes().chain(data) {
                id = (id ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
            writeln!(files, "    ({name:?}, include_bytes!({path:?})),").unwrap();
        }
    }
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("bundle.rs");
    let text = format!(
        "const ID: &str = \"{id:016x}\";\nstatic FILES: &[(&str, &[u8])] = &[\n{files}];\n"
    );
    fs::write(out, text).unwrap();
}
