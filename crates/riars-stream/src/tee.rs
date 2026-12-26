//! Two readers of one tap: the engine's copy of what goes on air, split into one for the
//! stream and one for the recorder (`record.rs`). Each has a ring as big as the tap; one
//! that is full or not read misses what it has no room for and never holds the other up.

use std::time::Duration;

use riars_core::audio::StreamTap;

/// Split `tap` in two equal copies, on a thread of its own that ends once both are dropped.
pub fn tee(mut tap: StreamTap) -> (StreamTap, StreamTap) {
    let capacity = tap.consumer.buffer().capacity();
    let (mut first, one) = rtrb::RingBuffer::new(capacity);
    let (mut second, two) = rtrb::RingBuffer::new(capacity);
    let copy = |consumer| StreamTap { consumer, sample_rate: tap.sample_rate, channels: tap.channels };
    let (one, two) = (copy(one), copy(two));
    std::thread::Builder::new()
        .name("riars-tee".into())
        .spawn(move || {
            while !(first.is_abandoned() && second.is_abandoned()) {
                pass(&mut tap, [&mut first, &mut second]);
                std::thread::sleep(Duration::from_millis(10));
            }
        })
        .expect("cannot start the tee thread");
    (one, two)
}

/// Whole frames only, so the channels never swap, as `outputs::pass` does.
fn pass(tap: &mut StreamTap, outs: [&mut rtrb::Producer<f32>; 2]) {
    let channels = tap.channels.max(1) as usize;
    let samples = tap.consumer.slots() / channels * channels;
    let Ok(chunk) = tap.consumer.read_chunk(samples) else { return };
    let (first, second) = chunk.as_slices();
    for to in outs {
        if let Ok(room) = to.write_chunk_uninit(samples) {
            room.fill_from_iter(first.iter().chain(second).copied());
        }
    }
    chunk.commit_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(c: &mut rtrb::Consumer<f32>) -> Vec<f32> {
        std::iter::from_fn(|| c.pop().ok()).collect()
    }

    #[test]
    fn both_get_every_frame_and_a_full_one_holds_nothing_up() {
        let (mut engine, consumer) = rtrb::RingBuffer::new(16);
        let mut tap = StreamTap { consumer, sample_rate: 48_000, channels: 2 };
        let (mut a, mut ra) = rtrb::RingBuffer::new(16);
        let (mut b, mut rb) = rtrb::RingBuffer::new(4);
        for sample in 0..5 {
            engine.push(sample as f32).unwrap();
        }
        // The fifth waits for its pair.
        pass(&mut tap, [&mut a, &mut b]);
        engine.push(5.0).unwrap();
        // `b` is full: it misses the last frame, `a` does not.
        pass(&mut tap, [&mut a, &mut b]);
        assert_eq!(read(&mut ra), [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(read(&mut rb), [0.0, 1.0, 2.0, 3.0]);
    }

    #[test]
    fn the_thread_passes_the_sound_on() {
        let (mut engine, consumer) = rtrb::RingBuffer::new(64);
        let (mut one, mut two) = tee(StreamTap { consumer, sample_rate: 48_000, channels: 2 });
        assert_eq!((one.consumer.buffer().capacity(), two.sample_rate, two.channels), (64, 48_000, 2));
        for sample in 0..8 {
            engine.push(sample as f32).unwrap();
        }
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while two.consumer.slots() < 8 {
            assert!(std::time::Instant::now() < end, "nothing came through");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(read(&mut one.consumer), (0..8).map(|s| s as f32).collect::<Vec<_>>());
        assert_eq!(read(&mut two.consumer).len(), 8);
    }
}
