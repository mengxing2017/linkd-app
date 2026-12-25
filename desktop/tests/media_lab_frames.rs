#[path = "../src/media_lab/frames.rs"]
mod frames;
#[path = "../src/media_lab/lifecycle.rs"]
mod lifecycle;

use frames::{
    Frame, FrameError, LatestFrame, MAX_HEIGHT, MAX_WIDTH, SYNTHETIC_HEIGHT, SYNTHETIC_WIDTH,
    pack_bgra,
};
use lifecycle::{Lifecycle, Phase, Selection, SelectionEffect, Source};
use std::time::Instant;

fn frame(run: u64, sequence: u64) -> Frame {
    Frame {
        run,
        sequence,
        sampled_at: Instant::now(),
        image: pack_bgra(c"BGRA", 1, 1, 4, &[9; 4]).unwrap(),
    }
}

#[test]
fn packing_skips_row_padding_and_accepts_short_final_padding() {
    let bytes = [1, 2, 3, 4, 0, 0, 5, 6, 7, 8];
    assert_eq!(
        pack_bgra(c"BGRA", 1, 2, 6, &bytes).unwrap().into_parts(),
        (1, 2, vec![1, 2, 3, 4, 5, 6, 7, 8])
    );
}

#[test]
fn rejects_unknown_format_stride_dimensions_and_truncated_data() {
    let bytes = [0; 16];
    for (format, width, height, stride, data, error) in [
        (c"I420", 2, 2, 8, &bytes[..], FrameError::UnsupportedFormat),
        (c"BGRA", 2, 2, -8, &bytes[..], FrameError::InvalidStride),
        (c"BGRA", 2, 2, 4, &bytes[..], FrameError::InvalidStride),
        (c"BGRA", 0, 2, 8, &bytes[..], FrameError::InvalidDimensions),
        (
            c"BGRA",
            MAX_WIDTH + 1,
            MAX_HEIGHT,
            8,
            &bytes[..],
            FrameError::CapacityExceeded,
        ),
        (
            c"BGRA",
            MAX_WIDTH,
            MAX_HEIGHT,
            MAX_WIDTH as i32 * 4,
            &bytes[..],
            FrameError::CapacityExceeded,
        ),
        (c"BGRA", 2, 2, 8, &bytes[..15], FrameError::TruncatedBuffer),
    ] {
        assert_eq!(pack_bgra(format, width, height, stride, data), Err(error));
    }
}

#[test]
fn converts_rgba_and_accepts_window_size_changes_above_synthetic_dimensions() {
    assert_eq!(
        pack_bgra(c"RGBA", 1, 1, 4, &[1, 2, 3, 4])
            .unwrap()
            .into_parts(),
        (1, 1, vec![3, 2, 1, 4])
    );
    let mut mailbox = LatestFrame::default();
    mailbox.start(1);
    for (index, (width, height)) in [(SYNTHETIC_WIDTH + 1, SYNTHETIC_HEIGHT + 1), (641, 359)]
        .into_iter()
        .enumerate()
    {
        let stride = width as usize * 4;
        let data = vec![42; stride * height as usize];
        let image = pack_bgra(c"BGRA", width, height, stride as i32, &data).unwrap();
        mailbox.publish(Frame {
            image,
            ..frame(1, index as u64 + 1)
        });
        let (latest, _) = mailbox.take(1).unwrap();
        assert_eq!(latest.image.into_parts(), (width, height, data));
    }
}

#[test]
fn slow_consumer_only_receives_latest_frame() {
    let mut mailbox = LatestFrame::default();
    mailbox.start(1);
    for sequence in 1..=20 {
        mailbox.publish(frame(1, sequence));
    }
    let (latest, replaced) = mailbox.take(1).unwrap();
    assert_eq!((latest.sequence, replaced), (20, 19));
    assert_eq!(latest.image.into_parts(), (1, 1, vec![9; 4]));
    assert!(latest.sampled_at <= Instant::now());
    mailbox.publish(frame(1, 19));
    mailbox.publish(frame(1, 20));
    assert!(mailbox.take(1).is_none());
}

#[test]
fn a_capture_request_requires_confirmation_and_is_mutually_exclusive_with_synthetic() {
    let mut lifecycle = Lifecycle::default();
    let capture = lifecycle.begin(Source::LocalCapture).unwrap();
    assert_eq!(lifecycle.phase(), Phase::Selecting);
    assert!(!lifecycle.accepts_frames(capture));
    assert!(!lifecycle.submitted_frame(capture));
    assert_eq!(lifecycle.begin(Source::Synthetic), None);
    assert_eq!(
        lifecycle.resolve_selection(capture, Selection::Confirmed),
        SelectionEffect::StartCapture
    );
    assert_eq!(
        lifecycle.resolve_selection(capture, Selection::Confirmed),
        SelectionEffect::Ignore
    );
    assert_eq!(lifecycle.phase(), Phase::WaitingForFrame);
    assert!(lifecycle.submitted_frame(capture));
    assert_eq!(lifecycle.phase(), Phase::Previewing);
}

#[test]
fn refusing_or_cancelling_selection_never_enables_frames() {
    let mut lifecycle = Lifecycle::default();
    for selection in [
        Selection::Cancelled,
        Selection::Denied,
        Selection::Unsupported,
    ] {
        let capture = lifecycle.begin(Source::LocalCapture).unwrap();
        assert_eq!(
            lifecycle.resolve_selection(capture, selection),
            SelectionEffect::KeepStopped
        );
        assert_eq!(lifecycle.phase(), Phase::Idle);
        assert!(!lifecycle.accepts_frames(capture));
        assert_eq!(
            lifecycle.resolve_selection(capture, Selection::Confirmed),
            SelectionEffect::Ignore
        );
    }
}

#[test]
fn stopping_selection_or_preview_prevents_old_results_from_affecting_retries() {
    let mut lifecycle = Lifecycle::default();
    let selection = lifecycle.begin(Source::LocalCapture).unwrap();
    assert!(lifecycle.stop(selection));
    assert!(!lifecycle.stop(selection));
    assert_eq!(
        lifecycle.resolve_selection(selection, Selection::Confirmed),
        SelectionEffect::Ignore
    );
    assert_eq!(lifecycle.begin(Source::Synthetic), None);
    assert!(lifecycle.finish(selection));

    let synthetic = lifecycle.begin(Source::Synthetic).unwrap();
    assert!(!lifecycle.finish(selection));
    assert_eq!(
        lifecycle.resolve_selection(selection, Selection::Denied),
        SelectionEffect::Ignore
    );
    assert!(lifecycle.submitted_frame(synthetic));
    assert!(lifecycle.stop(synthetic));
    assert!(!lifecycle.submitted_frame(synthetic));
    assert!(lifecycle.finish(synthetic));

    let retry = lifecycle.begin(Source::LocalCapture).unwrap();
    assert_eq!(
        lifecycle.resolve_selection(selection, Selection::Confirmed),
        SelectionEffect::Ignore
    );
    assert!(!lifecycle.finish(synthetic));
    assert!(!lifecycle.submitted_frame(retry));
}

#[test]
fn stopped_and_old_runs_cannot_repopulate_or_clear_the_next_run() {
    let mut mailbox = LatestFrame::default();
    mailbox.start(1);
    mailbox.publish(frame(1, 1));
    mailbox.stop(1);
    mailbox.stop(1);
    mailbox.publish(frame(1, 2));
    assert!(mailbox.take(1).is_none());
    mailbox.start(2);
    mailbox.publish(frame(2, 1));
    mailbox.publish(frame(1, 3));
    mailbox.stop(1);
    assert!(mailbox.take(1).is_none());
    let (latest, replaced) = mailbox.take(2).unwrap();
    assert_eq!((latest.run, latest.sequence, replaced), (2, 1, 0));
}
