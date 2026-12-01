fn main() -> anyhow::Result<()> {
    synthlib::run_cli(std::env::args_os().skip(1))
}
