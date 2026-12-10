use anyhow::{Context, Result};
use benzi_core::naming::{content_tags, parse};
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

#[derive(Default)]
struct Counts {
    total: usize,
    standard: usize,
    field_hits: [usize; 11],
    tolerant: usize,
    unknown_fragments: usize,
    content_works: usize,
    content_hits: usize,
}

impl Counts {
    fn record(&mut self, name: &str) {
        let name = archive_stem(name);
        let parsed = parse(name);
        let fields = [
            parsed.event.is_some(),
            parsed.circle.is_some(),
            !parsed.authors.is_empty(),
            !parsed.title.is_empty(),
            parsed.parody.is_some(),
            parsed.magazine.is_some(),
            !parsed.languages.is_empty(),
            !parsed.groups.is_empty(),
            !parsed.attributes.is_empty(),
            parsed.personal.is_some(),
            !parsed.unknown.is_empty(),
        ];
        self.total += 1;
        self.standard += usize::from(fields[2] && fields[3] && !parsed.tolerant);
        for (count, present) in self.field_hits.iter_mut().zip(fields) {
            *count += usize::from(present);
        }
        self.tolerant += usize::from(parsed.tolerant);
        self.unknown_fragments += parsed.unknown.len();
        let hits = content_tags(&parsed.title).len();
        self.content_works += usize::from(hits > 0);
        self.content_hits += hits;
    }

    fn print(&self) {
        let denominator = self.total.max(1) as f64;
        print!(
            "{} {} {:.4}",
            self.total,
            self.standard,
            100.0 * self.standard as f64 / denominator,
        );
        // 字段顺序与 S003 §6.1 一致，命中数按作品计。
        for count in self.field_hits {
            print!(" {count}");
        }
        println!(
            " {} {} {} {} {:.4}",
            self.tolerant,
            self.unknown_fragments,
            self.content_works,
            self.content_hits,
            self.content_hits as f64 / denominator,
        );
    }
}

fn archive_stem(name: &str) -> &str {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return name;
    };
    if !stem.is_empty()
        && ["zip", "cbz", "rar", "cbr", "7z", "cb7"]
            .iter()
            .any(|ext| extension.eq_ignore_ascii_case(ext))
    {
        stem
    } else {
        name
    }
}

pub(super) fn run(path: &Path) -> Result<()> {
    let file = File::open(path).context("无法打开待统计文件")?;
    let mut counts = Counts::default();
    for (index, line) in BufReader::new(file).lines().enumerate() {
        let line = line.context("无法读取待统计文件中的 UTF-8 文本")?;
        let line = if index == 0 {
            line.strip_prefix('\u{feff}').unwrap_or(&line)
        } else {
            &line
        };
        counts.record(line);
    }
    counts.print();
    Ok(())
}
