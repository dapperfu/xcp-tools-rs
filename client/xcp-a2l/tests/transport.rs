//! Purpose: Check the dk_xcp_transport_cfg reader and the A2L blocks it produces against
//! `transport_fixture.c`, built as an object file for the host and for big-endian PowerPC.
//! Rationale: The fixture copies the firmware's layout, so a drift on either side fails here.
//! Assumptions: `cc` (or $CC) builds host objects; the PowerPC cases are skipped when clang
//! cannot target powerpc-none-eabi.
//! Reference: Req: XCP-014-2, XCP-014-3 (simulink_DEVKIT-MPC5744P reqs/sss/SSS-003; AT-10)

use std::path::{Path, PathBuf};
use std::process::Command;
use xcp_a2l::transport::{Link, if_data, max_odt_entry, read_transports};

fn build(case: &str, ppc: bool) -> Option<PathBuf> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "transport_{case}_{}.o",
        if ppc { "ppc" } else { "host" }
    ));
    let mut cmd = if ppc {
        let mut c = Command::new("clang");
        c.args(["--target=powerpc-none-eabi", "-ffreestanding"]);
        c
    } else {
        Command::new(std::env::var("CC").unwrap_or_else(|_| "cc".into()))
    };
    let ok = cmd
        .args(["-c", "-g", &format!("-DCASE_{case}")])
        .arg(here.join("tests/transport_fixture.c"))
        .arg("-o")
        .arg(&out)
        .status()
        .ok()?
        .success();
    ok.then_some(out)
}

fn read(case: &str, ppc: bool) -> Option<Result<Vec<xcp_a2l::transport::Transport>, String>> {
    let path = build(case, ppc)?;
    let data = std::fs::read(&path).unwrap();
    let file = object::File::parse(&*data).unwrap();
    Some(read_transports(&file))
}

fn each_target(f: impl Fn(bool)) {
    for ppc in [false, true] {
        if build("NONE", ppc).is_none() {
            eprintln!(
                "skipping {} target: no compiler",
                if ppc { "PowerPC" } else { "host" }
            );
            continue;
        }
        f(ppc);
    }
}

#[test]
fn can_and_uart_entries() {
    each_target(|ppc| {
        let t = read("CAN", ppc).unwrap().unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(
            t[0].link,
            Link::Can {
                cro_id: 0x7E0,
                dto_id: 0x7E8,
                extended: false
            }
        );
        assert_eq!((t[0].rate, t[0].max_cto, t[0].max_dto), (500_000, 8, 8));
        assert_eq!(t[1].link, Link::Uart { format: 1 });
        assert_eq!((t[1].instance, t[1].rate, t[1].max_cto), (1, 115_200, 64));
        assert_eq!(t[0].timeouts, [1000, 2000, 0, 10000, 1000, 1000, 200]);
        let (head, tail) = if_data(&t, !ppc);
        assert!(
            head.contains("/begin PROTOCOL_LAYER 0x0100 1000 2000 0 10000 1000 1000 200 64 64")
        );
        assert!(tail.contains("CAN_ID_MASTER 0x7E0 CAN_ID_SLAVE 0x7E8 BAUDRATE 500000"));
        assert!(tail.contains("/begin XCP_ON_SCI 0x0100 115200 "));
        assert!(tail.contains("parity even, 1 stop bit(s)"));
    });
}

#[test]
fn extended_identifiers_set_bit_31() {
    each_target(|ppc| {
        let t = read("EXTENDED", ppc).unwrap().unwrap();
        let (_, tail) = if_data(&t, !ppc);
        assert!(
            tail.contains("CAN_ID_MASTER 0x98DA00F1 CAN_ID_SLAVE 0x98DAF100"),
            "{tail}"
        );
    });
}

#[test]
fn record_without_a_symbol_is_read_from_its_section() {
    each_target(|ppc| {
        let t = read("SECTION", ppc).unwrap().unwrap();
        assert_eq!(t.len(), 1);
        let (_, tail) = if_data(&t, !ppc);
        assert!(
            tail.contains("CAN_ID_MASTER 0x7E0 CAN_ID_SLAVE 0x7E1"),
            "{tail}"
        );
        // A CAN packet of 8 bytes, less the PID and the timestamp.
        assert_eq!(max_odt_entry(&t), 3);
    });
}

#[test]
fn no_record_gives_no_blocks() {
    each_target(|ppc| {
        let t = read("NONE", ppc).unwrap().unwrap();
        assert!(t.is_empty());
        assert_eq!(max_odt_entry(&t), 0xF8);
        assert_eq!(if_data(&t, !ppc), (String::new(), String::new()));
    });
}

#[test]
fn bad_version_fails_naming_the_field() {
    each_target(|ppc| {
        let e = read("BAD_VERSION", ppc).unwrap().unwrap_err();
        assert!(e.contains("dk_xcp_transport_cfg[0].version"), "{e}");
    });
}

#[test]
fn equal_cro_and_dto_fails_naming_the_field() {
    each_target(|ppc| {
        let e = read("SAME_ID", ppc).unwrap().unwrap_err();
        assert!(
            e.contains("dk_xcp_transport_cfg[0].dto_id: equals cro_id 0x7E0"),
            "{e}"
        );
    });
}
