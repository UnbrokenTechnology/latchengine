//! Reference contact count: every pair, no grid.

/// Pairs with centre distance ≤ `reach` (O(n²), for small scenes).
pub fn pairs_within(positions: &[[i32; 3]], reach: i64) -> u64 {
    let reach_sq = reach * reach;
    let mut pairs = 0;
    for (i, a) in positions.iter().enumerate() {
        for b in &positions[i + 1..] {
            let d: i64 = (0..3).map(|k| (i64::from(a[k]) - i64::from(b[k])).pow(2)).sum();
            pairs += u64::from(d <= reach_sq);
        }
    }
    pairs
}
