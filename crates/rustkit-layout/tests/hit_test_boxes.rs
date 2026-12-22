//! `LayoutBox::hit_test` on hand-built boxes.

use rustkit_css::ComputedStyle;
use rustkit_layout::{BoxType, Dimensions, LayoutBox, Rect};

/// Test hit testing.
#[test]
fn test_hit_testing_basic() {
    let style = ComputedStyle::new();
    let mut root = LayoutBox::new(BoxType::Block, style.clone());

    // Set up dimensions for root
    root.dimensions = Dimensions {
        content: Rect::new(0.0, 0.0, 800.0, 600.0),
        ..Default::default()
    };

    // Hit inside
    let result = root.hit_test(100.0, 100.0);
    assert!(result.is_some());
    let hit = result.unwrap();
    assert_eq!(hit.local_x, 100.0);
    assert_eq!(hit.local_y, 100.0);
    assert_eq!(hit.depth, 0);

    // Hit outside
    let result = root.hit_test(900.0, 700.0);
    assert!(result.is_none());
}

/// Test hit testing with children.
#[test]
fn test_hit_testing_children() {
    let style = ComputedStyle::new();
    let mut root = LayoutBox::new(BoxType::Block, style.clone());

    root.dimensions = Dimensions {
        content: Rect::new(0.0, 0.0, 800.0, 600.0),
        ..Default::default()
    };

    // Add a child
    let mut child = LayoutBox::new(BoxType::Block, style.clone());
    child.dimensions = Dimensions {
        content: Rect::new(100.0, 100.0, 200.0, 200.0),
        ..Default::default()
    };
    root.children.push(child);

    // Hit inside child
    let result = root.hit_test(150.0, 150.0);
    assert!(result.is_some());
    let hit = result.unwrap();
    assert_eq!(hit.depth, 1); // Child is at depth 1

    // Hit outside child but inside root
    let result = root.hit_test(50.0, 50.0);
    assert!(result.is_some());
    let hit = result.unwrap();
    assert_eq!(hit.depth, 0); // Root is at depth 0
}
