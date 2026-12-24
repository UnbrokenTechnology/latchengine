/// How far beyond its own entities a server has copies of other servers'
/// ones, along x and z in engine units. `None`: nothing is missing, or
/// nobody said.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CopyMargin(pub Option<u32>);

impl CopyMargin {
    /// In a debug build, panic if a query looks farther than the copies
    /// reach: its answer would differ from that of one server.
    #[inline]
    pub fn check(self, looks: i64) {
        debug_assert!(
            self.0.is_none_or(|margin| looks <= i64::from(margin)),
            "a query looks {looks} units far, but the border margin is {:?} (docs/border-exchange.md)",
            self.0
        );
    }
}
