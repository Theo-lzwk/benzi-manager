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
    fs::create_dir(&data).unwrap();
    sample(&protected);
    sample(&nested);
    for path in [&protected, &nested] {
        let result = cli(
            &protected,
            &data,
            &[
                "synth-mutate",
                "--library",
                path.to_str().unwrap(),
                "--percent",
                "100",
            ],
        );
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("禁止写入资料库"));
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
fn watch_bench_refuses_library_even_inside_data_and_refuses_outside_data() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("data");
    let library = data.join("readonly");
    let nested = library.join("nested");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir(&outside).unwrap();
    for (path, reason) in [
        (&nested, "禁止写入资料库"),
        (&outside, "测试目录必须在数据目录下"),
    ] {
        let output = cli(
            &library,
            &data,
            &[
                "watch-bench",
                "--dir",
                path.to_str().unwrap(),
                "--books",
                "1",
                "--quiet-ms",
                "50",
            ],
        );
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(reason));
        assert!(fs::read_dir(path).unwrap().next().is_none());
    }
}

#[cfg(windows)]
#[test]
fn watch_bench_reports_last_write_latency_and_no_missing_books() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("synthetic");
    let library = tmp.path().join("readonly");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&library).unwrap();
    let output = cli(
        &library,
        tmp.path(),
        &[
            "watch-bench",
            "--dir",
            dir.to_str().unwrap(),
            "--books",
            "3",
            "--quiet-ms",
            "300",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("p50=") && stdout.contains("p95="));
    assert!(stdout.contains("missing=0  early=0"));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
}

#[test]
fn mutation_reuses_baseline_and_cold_uses_one_round() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("data/合成");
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
            if cache == "cold" { "3" } else { "1" },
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
    assert_eq!(inc["runs"][0]["runs"].as_array().unwrap().len(), 1);
    let r = &inc["runs"][0]["runs"][0];
    assert_eq!(r["added"], 2);
    assert_eq!(r["missing"], 6);
    assert_eq!(r["relinked"], 4);
}

#[test]
fn mutate_requires_data_descendant_and_disjoint_registered_roots() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("data");
    let library = data.join("protected");
    let registered = data.join("registered");
    for p in [&library, &registered] {
        sample(p);
    }
    let db = benzi_core::db::LibraryDb::open(&data).unwrap();
    #[cfg(windows)]
    let (mount, rel, serial) = {
        let (mount, rel) = benzi_platform::split_volume_path(&registered).unwrap();
        (
            mount,
            rel,
            benzi_platform::volume_of(&registered).unwrap().serial,
        )
    };
    #[cfg(not(windows))]
    let (mount, rel, serial) = (data.clone(), "registered".to_owned(), 1u32);
    db.write(move |tx| {
        tx.execute("INSERT INTO volumes(serial,last_mount,last_seen_at) VALUES(?1,?2,0)",
            rusqlite::params![serial,mount.to_str().unwrap()])?;
        tx.execute("INSERT INTO roots(volume_id,rel_path,display_name,enabled,added_at) VALUES(1,?1,'测试',0,0)",[rel])?;
        Ok(())
    }).unwrap();
    let outside = tmp.path().join("outside");
    let inside_library = library.join("inner");
    let inside_registered = registered.join("inner");
    for p in [&outside, &inside_library, &inside_registered] {
        sample(p);
    }
    for (p, reason) in [
        (&outside, "BENZI_DATA_DIR"),
        (&data, "BENZI_DATA_DIR"),
        (&inside_library, "资料库"),
        (&inside_registered, "已登记"),
        (&registered, "已登记"),
    ] {
        let result = cli(
            &library,
            &data,
            &[
                "synth-mutate",
                "--library",
                p.to_str().unwrap(),
                "--percent",
                "100",
            ],
        );
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(reason),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    // 从有合法合成布局的祖先也不能移动或删除已登记根目录。
    let ancestor = data.join("ancestor");
    sample(&ancestor);
    fs::rename(&registered, ancestor.join("registered")).unwrap();
    db.write(|tx| {
        let rel: String = tx.query_row("SELECT rel_path FROM roots", [], |r| r.get(0))?;
        let rel = format!("{}ancestor/registered", rel.trim_end_matches("registered"));
        tx.execute("UPDATE roots SET rel_path=?1", [rel])?;
        Ok(())
    })
    .unwrap();
    let result = cli(
        &library,
        &data,
        &["synth-mutate", "--library", ancestor.to_str().unwrap()],
    );
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("已登记"));
}

#[test]
fn partial_file_baseline_reports_counts_and_rechecks_saved_scan() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("library");
    let data = tmp.path().join("data");
    sample(&root);
    fs::write(root.join("broken.zip"), b"zip").unwrap();
    let out = tmp.path().join("report.json");
    let result = cli(
        &root,
        &data,
        &[
            "scan-bench",
            "--library",
            root.to_str().unwrap(),
            "--mode",
            "full",
            "--threads",
            "1",
            "--rounds",
            "1",
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&fs::read(out).unwrap()).unwrap();
    let run = &report["runs"][0]["runs"][0];
    assert_eq!(run["status"], "partial");
    assert_eq!(run["issues_by_code"]["corrupt_file"], 1);
    let base = data.join("bench/T-P1-002");
    let dir = fs::read_dir(base)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_dir())
        .unwrap();
    let db = benzi_core::db::LibraryDb::open(dir.join("baseline")).unwrap();
    db.write(|tx| {
        tx.execute(
            "INSERT INTO scan_issues(scan_id,rel_path,code) VALUES(1,'sub','io')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let result = cli(
        &root,
        &data,
        &[
            "scan-bench",
            "--library",
            root.to_str().unwrap(),
            "--mode",
            "incremental",
            "--threads",
            "1",
            "--rounds",
            "1",
        ],
    );
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("io"));
}

#[cfg(windows)]
#[test]
fn directory_issue_rejects_full_and_incremental_setup() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("root");
    let data = tmp.path().join("data");
    sample(&root);
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(0x02000000)
        .open(root.join("分類－00"))
        .unwrap();
    for (mode, cache) in [("incremental", "hot"), ("full", "cold")] {
        let result = cli(
            &root,
            &data,
            &[
                "scan-bench",
                "--library",
                root.to_str().unwrap(),
                "--mode",
                mode,
                "--cache",
                cache,
                "--threads",
                "1",
                "--rounds",
                "1",
            ],
        );
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("目录级"),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[cfg(windows)]
#[test]
fn directory_issue_rejects_measured_incremental_run() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("root");
    let data = tmp.path().join("data");
    sample(&root);
    let bench = |mode| {
        cli(
            &root,
            &data,
            &[
                "scan-bench",
                "--library",
                root.to_str().unwrap(),
                "--mode",
                mode,
                "--cache",
                "cold",
                "--threads",
                "1",
            ],
        )
    };
    let full = bench("full");
    assert!(
        full.status.success(),
        "{}",
        String::from_utf8_lossy(&full.stderr)
    );
    let base = fs::read_dir(data.join("bench/T-P1-002"))
        .unwrap()
        .map(|entry| entry.unwrap().path().join("baseline"))
        .find(|path| path.is_dir())
        .unwrap();
    let db = benzi_core::db::LibraryDb::open(base).unwrap();
    db.write(|tx| {
        tx.execute("UPDATE dirs SET mtime_ns=-1 WHERE rel_path='分類－00'", [])?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(0x02000000)
        .open(root.join("分類－00"))
        .unwrap();
    let inc = bench("incremental");
    assert!(!inc.status.success());
    assert!(String::from_utf8_lossy(&inc.stderr).contains("增量检查含目录级"));
}
