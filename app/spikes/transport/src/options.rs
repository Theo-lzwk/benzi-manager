use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;

#[derive(Clone, Serialize)]
pub(crate) struct Options {
    pub auto: bool,
    pub quick: bool,
    pub seed: u64,
    pub rounds: usize,
    pub pages: usize,
    pub covers: usize,
    pub turns: usize,
    pub large: usize,
    pub cache_covers: usize,
}

impl Options {
    pub(crate) fn parse() -> Result<Self> {
        let args = std::env::args().skip(1).collect::<Vec<_>>();
        let quick = args.iter().any(|s| s == "--quick");
        let mut options = Self {
            auto: false,
            quick,
            seed: 42,
            rounds: if quick { 1 } else { 5 },
            pages: if quick { 30 } else { 800 },
            covers: if quick { 16 } else { 500 },
            turns: if quick { 16 } else { 200 },
            large: if quick { 2 } else { 20 },
            cache_covers: if quick { 8 } else { 100 },
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--quick" => continue,
                "--auto" => {
                    options.auto = true;
                    continue;
                }
                "--help" | "-h" => {
                    println!("transport-spike [--auto] [--quick] [--seed N] [--rounds N] [--pages N] [--covers N] [--turns N] [--large N] [--cache-covers N]");
                    std::process::exit(0);
                }
                _ => {}
            }
            let value = args
                .next()
                .context("缺少数值参数")?
                .parse::<u64>()
                .context("参数必须是非负整数")?;
            if arg == "--seed" {
                options.seed = value;
                continue;
            }
            let n = usize::try_from(value)?;
            ensure!(n > 0, "样本数和轮数必须大于零");
            match arg.as_str() {
                "--rounds" => options.rounds = n,
                "--pages" => options.pages = n,
                "--covers" => options.covers = n,
                "--turns" => options.turns = n,
                "--large" => options.large = n,
                "--cache-covers" => options.cache_covers = n,
                _ => bail!("未知的命令行选项，请使用 --help"),
            }
        }
        options.turns = options.turns.min(options.pages);
        options.cache_covers = options.cache_covers.min(options.covers);
        ensure!(options.large <= options.pages, "大图数量超过页面样本数");
        Ok(options)
    }
}
