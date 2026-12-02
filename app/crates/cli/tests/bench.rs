use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn cli(library: &Path, data: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_benzi"))
        .env("BENZI_LIBRARY", library)
        .env("BENZI_DATA_DIR", data)
        .args(args)
        .output()
        .unwrap()
}
fn sample(root: &Path) {
    for i in 0..8 {
        let book = root.join(format!("分類－00/棚－00/{:06}－作者/{i:06}－册", i % 2));
        fs::create_dir_all(&book).unwrap();
        fs::write(book.join("01.jpg"), [i]).unwrap();
    }
}
#[test]
fn protected_library_and_nested_output_refused() {
    let tmp = tempdir().unwrap();
    let protected = tmp.path().join("只读");
    let data = tmp.path().join("data");
    let nested = protected.join("子库");
    sample(&protected);
    sample(&nested);
    for path in [&protected, &nested] {
        assert!(!cli(
            &protected,
            &data,
            &[
                "synth-mutate",
                "--library",
                path.to_str().unwrap(),
                "--percent",
                "100"
            ]
        )
        .status
        .success());
    }
    let out = protected.join("results.json");
    assert!(!cli(
        &protected,
        &data,
        &[
            "scan-bench",
            "--library",
            nested.to_str().unwrap(),
            "--out",
            out.to_str().unwrap()
        ]
    )
    .status
    .success());
    assert!(!out.exists());
    assert!(!cli(
        &protected,
        &nested,
        &["scan-bench", "--library", nested.to_str().unwrap()]
    )
    .status
    .success());
    assert!(!nested.join("bench").exists());
}

#[test]
fn mutation_reuses_baseline_and_cold_uses_one_round() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("合成");
    sample(&root);
    let protected = tmp.path().join("只读");
    fs::create_dir(&protected).unwrap();
    let data = tmp.path().join("data");
    let scan = |mode: &str, cache: &str, out: &Path, options: &[&str]| {
        let mut args = vec![
            "scan-bench",
            "--library",
            root.to_str().unwrap(),
            "--threads",
            "8,1",
            "--mode",
            mode,
            "--cache",
            cache,
            "--rounds",
            "1",
            "--out",
            out.to_str().unwrap(),
        ];
        args.extend(options);
        let res = cli(&protected, &data, &args);
        assert!(
            res.status.success(),
            "{}",
            String::from_utf8_lossy(&res.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&fs::read(out).unwrap()).unwrap()
    };
    let full = scan(
        "full",
        "hot",
        &tmp.path().join("full.json"),
        &["--prepare-fingerprints"],
    );
    assert_eq!(full["dataset"]["books"], 8);
    let mutated = cli(
        &protected,
        &data,
        &[
            "synth-mutate",
            "--library",
            root.to_str().unwrap(),
            "--percent",
            "100",
            "--seed",
            "42",
        ],
    );
    assert!(
        mutated.status.success(),
        "{}",
        String::from_utf8_lossy(&mutated.stderr)
    );
    let inc = scan("incremental", "cold", &tmp.path().join("inc.json"), &[]);
    assert_eq!(inc["runs"].as_array().unwrap().len(), 1);
    assert_eq!(inc["runs"][0]["threads"], 8);
    let r = &inc["runs"][0]["runs"][0];
    assert_eq!(r["added"], 2);
    assert_eq!(r["missing"], 6);
    assert_eq!(r["relinked"], 4);
}
