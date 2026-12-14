mod station;
fn main() -> latch_runtime::Result<()> {
    station::station()?.run()
}
