//! Miri-covered tests for externally borrowed, non-transferable bytes objects (`BorrowedSpan` / `BorrowedGuard`).

use sg_heap::{BorrowedSpan, BytesInfo, Config, Heap, BYTES};
use sg_value::Value;

const BYTES_KIND: u16 = BYTES | 1;

#[test]
fn borrowed_bytes_shares_writes_and_detaches_on_guard_drop() {
    let heap = Heap::<Value>::new(Config::default());
    let mut backing = vec![10u8, 20, 30, 40, 50, 60, 70, 80];

    let scope = heap.scope();
    // SAFETY: `backing` outlives `guard` and is never reallocated while `guard` is live; no Rust slice to
    // `backing` coexists with heap reads/writes below.
    let (span, guard) = unsafe { BorrowedSpan::new(backing.as_mut_ptr(), backing.len()) };
    let bytes = scope.borrow_bytes(BYTES_KIND, span).unwrap();

    assert_eq!(heap.external_bytes(), 0, "borrowed spans are not double-counted as heap-owned external bytes");
    assert!(!heap.is_bytes_transferable(scope.get(bytes)));
    assert_eq!(heap.bytes_info(scope.get(bytes)), Some(BytesInfo { length: 8, maximum: None, detached: false }));

    // Heap write is immediately visible to Rust owner.
    assert!(heap.write_bytes(scope.get(bytes), 2, [99u8, 100]));
    assert_eq!(&backing[2..4], &[99, 100]);

    // Rust owner write is immediately visible to heap reads and lent slices.
    backing[5] = 77;
    assert_eq!(heap.read_bytes::<1>(scope.get(bytes), 5), Some([77]));
    assert_eq!(heap.lend_bytes(scope.get(bytes), 4, 3, |s| s.to_vec()), Some(vec![50, 77, 70]));

    // Resizing and transferring are refused without detaching.
    assert_eq!(scope.set_bytes_length(bytes, 4), Ok(false));
    assert_eq!(scope.transfer_bytes(bytes, 8, None), Ok(None));
    assert_eq!(heap.bytes_info(scope.get(bytes)), Some(BytesInfo { length: 8, maximum: None, detached: false }));

    // Dropping the guard and then the backing Vec immediately turns the bytes object detached; no UAF on access.
    drop(guard);
    drop(backing);

    assert_eq!(heap.bytes_info(scope.get(bytes)), Some(BytesInfo { length: 0, maximum: None, detached: true }));
    assert_eq!(heap.read_bytes::<1>(scope.get(bytes), 0), None);
    assert!(!heap.write_bytes(scope.get(bytes), 0, [1u8]));
    assert_eq!(heap.lend_bytes(scope.get(bytes), 0, 1, |s| s.len()), None);
    assert_eq!(heap.lend_bytes(scope.get(bytes), 0, 0, |s| s.len()), None);
}

#[test]
fn zero_length_borrowed_bytes_and_gc_sweep_do_not_free_owner() {
    let heap = Heap::<Value>::new(Config::default());
    let mut backing = vec![1u8, 2, 3, 4];

    {
        let scope = heap.scope();
        // Zero-length span (e.g. WebAssembly.Memory({ initial: 0 })).
        // SAFETY: zero-length span never dereferences any pointer.
        let (zero_span, zero_guard) = unsafe { BorrowedSpan::new(std::ptr::null_mut(), 0) };
        let zero = scope.borrow_bytes(BYTES_KIND, zero_span).unwrap();
        assert!(!heap.is_bytes_transferable(scope.get(zero)));
        assert_eq!(heap.bytes_info(scope.get(zero)), Some(BytesInfo { length: 0, maximum: None, detached: false }));
        assert_eq!(heap.lend_bytes(scope.get(zero), 0, 0, |s| s.len()), Some(0));
        zero_guard.detach();
        assert_eq!(heap.bytes_info(scope.get(zero)), Some(BytesInfo { length: 0, maximum: None, detached: true }));
        assert_eq!(heap.lend_bytes(scope.get(zero), 0, 0, |s| s.len()), None);

        // Non-empty borrowed span whose JS object dies before the Rust owner: GC sweep must not free `backing`.
        // SAFETY: `backing` outlives `guard`.
        let (span, _guard) = unsafe { BorrowedSpan::new(backing.as_mut_ptr(), backing.len()) };
        let _dead = scope.borrow_bytes(BYTES_KIND, span).unwrap();
    }

    heap.collect();
    // `backing` must still be valid and untouched after GC swept `_dead`.
    assert_eq!(backing, vec![1, 2, 3, 4]);
}
