//! Rectangle helpers shared by the AIR parser and the collision code.

/// Ensures a rectangle is stored as `[left, top, right, bottom]`.
///
/// Port of `NormalizeRect` from `src/common.go`.
pub fn normalize_rect<T: PartialOrd + Copy>(mut rect: [T; 4]) -> [T; 4] {
    if rect[0] > rect[2] {
        rect.swap(0, 2);
    }
    if rect[1] > rect[3] {
        rect.swap(1, 3);
    }
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_inverted_edges() {
        assert_eq!(normalize_rect([10, 20, -5, -1]), [-5, -1, 10, 20]);
    }

    #[test]
    fn leaves_ordered_rect_untouched() {
        let r = [1.0f32, 2.0, 3.0, 4.0];
        assert_eq!(normalize_rect(r), r);
    }
}
