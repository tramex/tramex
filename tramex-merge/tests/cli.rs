use std::path::Path;
use std::process::Command;

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

fn cell() -> &'static str {
    "# Cell 0x01: nr_arfcn=632628 pci=500 mode=TDD n_rb_dl=51 n_rb_ul=51 dl_mu=1 ul_mu=1\n"
}

fn phy(ue: &str) -> String {
    let cell = if ue == "019f" { "01" } else { "00" };
    format!(
        "00:00:01.000 [PHY] UL {ue} {cell} 479f     1.0 PUSCH: harq=0 prb=3 symb=0:14 k1=2 CW0: tb_len=100 mod=2 rv_idx=0 crc=OK ack=1\n"
    )
}

fn fixture(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let g = dir.join("g.log");
    let u = dir.join("u.log");
    let m = dir.join("m.log");
    write(&g, &format!("{}{}", cell(), phy("0001")));
    write(&u, &format!("{}{}", cell(), phy("019f")));
    write(&m, "00:00:03.000 [XYZ] UNKNOWN core-only\n");
    (g, u, m)
}

fn run(g: &Path, u: &Path, m: &Path, out: &Path, extra: &[&str]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tramex-merge"));
    command
        .arg("--gnb")
        .arg(g)
        .arg("--ue")
        .arg(u)
        .arg("--mme")
        .arg(m)
        .arg("--output")
        .arg(out);
    for value in extra {
        command.arg(value);
    }
    command.output().unwrap()
}

#[test]
fn cli_success_and_never_clobbers_output_or_input() {
    let dir = tempfile::tempdir().unwrap();
    let (g, u, m) = fixture(dir.path());
    let g_before = std::fs::read(&g).unwrap();
    let u_before = std::fs::read(&u).unwrap();
    let m_before = std::fs::read(&m).unwrap();
    let out = dir.path().join("merged.log");
    let result = run(&g, &u, &m, &out, &["--ue-offset-ms", "0", "--mme-offset-ms", "0"]);
    assert!(result.status.success(), "stderr: {}", String::from_utf8_lossy(&result.stderr));
    assert!(out.exists());
    let mut reopened = std::fs::File::open(&out).unwrap();
    let mut contents = String::new();
    use std::io::Read as _;
    reopened.read_to_string(&mut contents).unwrap();
    assert!(contents.starts_with("# TRAMEX-ENRICHED"));
    assert!(contents.ends_with("# TRAMEX-END\n"));
    assert_eq!(std::fs::read(&g).unwrap(), g_before);
    assert_eq!(std::fs::read(&u).unwrap(), u_before);
    assert_eq!(std::fs::read(&m).unwrap(), m_before);

    let existing = dir.path().join("existing.log");
    write(&existing, "keep");
    let result = run(&g, &u, &m, &existing, &["--ue-offset-ms", "0", "--mme-offset-ms", "0"]);
    assert!(!result.status.success());
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), "keep");

    let input_out = dir.path().join("g.log");
    let before = std::fs::read(&input_out).unwrap();
    let result = run(&g, &u, &m, &input_out, &["--ue-offset-ms", "0", "--mme-offset-ms", "0"]);
    assert!(!result.status.success());
    assert_eq!(std::fs::read(&input_out).unwrap(), before);
}

#[test]
fn cli_invalid_offset_and_missing_anchor_leave_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let (g, u, m) = fixture(dir.path());
    let out = dir.path().join("bad.log");
    let result = run(&g, &u, &m, &out, &["--ue-offset-ms", "not-a-number"]);
    assert!(!result.status.success());
    assert!(!out.exists());

    let emptyish = dir.path().join("empty-g.log");
    write(&emptyish, &format!("{}{}", cell(), "00:00:01.000 [XYZ] UNKNOWN no-anchor\n"));
    let out = dir.path().join("missing-anchor.log");
    let result = run(&emptyish, &u, &m, &out, &[]);
    assert!(!result.status.success());
    assert!(!out.exists());
}
