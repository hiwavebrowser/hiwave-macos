/// HIWAVE PATCH (gc-buffer-bytes): what may wait for a collection, by what the last one left.
#[test]
fn the_buffer_limit_follows_the_live_boxes_and_buffers() {
    const MIB: usize = 1 << 20;
    let limit = |boxes: usize, buffers: usize| crate::buffer_limit(boxes * MIB, buffers * MIB) / MIB;
    assert_eq!(limit(0, 0), 64);
    assert_eq!(limit(8, 0), 64);
    assert_eq!(limit(30, 0), 240);
    assert_eq!(limit(500, 0), 512);
    assert_eq!(limit(30, 100), 340);
    // Kept buffers: half as much again, so their collections get rarer as they grow.
    assert_eq!(limit(0, 1000), 1500);
    assert_eq!(crate::buffer_limit(usize::MAX, usize::MAX), usize::MAX);
}

mod miri {
    use boa_macros::{Finalize, Trace};

    use super::super::{Harness, run_test};
    use crate::{Gc, GcBox, GcRefCell, force_collect};

    #[test]
    fn gc_basic_cell_allocation() {
        run_test(|| {
            let gc_cell = Gc::new(GcRefCell::new(16_u16));

            force_collect();
            Harness::assert_collections(1);
            Harness::assert_bytes_allocated();
            assert_eq!(*gc_cell.borrow_mut(), 16);
        });
    }

    #[test]
    fn gc_basic_pointer_alloc() {
        run_test(|| {
            let gc = Gc::new(16_u8);

            force_collect();
            Harness::assert_collections(1);
            Harness::assert_bytes_allocated();
            assert_eq!(*gc, 16);

            drop(gc);
            force_collect();
            Harness::assert_collections(2);
            Harness::assert_empty_gc();
        });
    }

    #[test]
    // Takes too long to finish in miri
    #[cfg_attr(miri, ignore)]
    fn gc_recursion() {
        run_test(|| {
            #[derive(Debug, Finalize, Trace)]
            struct S {
                i: usize,
                next: Option<Gc<S>>,
            }

            const SIZE: usize = size_of::<GcBox<S>>();
            const COUNT: usize = 1_000_000;

            let mut root = Gc::new(S { i: 0, next: None });
            for i in 1..COUNT {
                root = Gc::new(S {
                    i,
                    next: Some(root),
                });
            }

            Harness::assert_bytes_allocated();
            Harness::assert_exact_bytes_allocated(SIZE * COUNT);

            drop(root);
            force_collect();
            Harness::assert_empty_gc();
        });
    }
}
