use super::*;

fn pcm() -> Arc<MixerBuffer> {
    let mut buffer = MixerBuffer::new();
    buffer.data = Some(vec![1, 0, 2, 0].into());
    buffer.size = 4;
    buffer.sampsize = 2;
    buffer.org_freq = 44100;
    buffer.org_channels = 1;
    Arc::new(buffer)
}

#[test]
fn command_admission_does_not_consume_pcm_and_retirement_waits_for_both_channels() {
    let (mut control, mut voice) = voice(44100);
    let buffer = pcm();
    control.send(Operation::Queue(1, buffer.clone()));
    control.send(Operation::Play);
    voice.commands();
    assert!(control.mailbox.returned.is_empty());
    assert_eq!(voice.sample(true), 0.75);
    assert_eq!(voice.sample(false), 0.75);
    assert!(control.mailbox.returned.is_empty());
    assert_eq!(voice.sample(true), 1.5);
    assert!(control.mailbox.returned.is_empty());
    assert_eq!(voice.sample(false), 1.5);
    let returned = control.mailbox.returned.pop().unwrap();
    assert!(returned.consumed);
    assert!(Arc::ptr_eq(&returned._buffer, &buffer));
}

#[test]
fn clearing_pending_commands_returns_pcm_without_completing_it_or_releasing_it_on_the_device() {
    let (mut control, mut voice) = voice(44100);
    let buffer = pcm();
    let retained = Arc::downgrade(&buffer);
    control.send(Operation::Queue(1, buffer));
    control.send(Operation::Play);
    control.epoch += 1;
    control.send(Operation::Clear);
    voice.commands();
    assert_eq!(voice.sample(true), 0.0);
    let returned = control.mailbox.returned.pop().unwrap();
    assert!(!returned.consumed);
    assert_eq!(returned.epoch, 1);
    assert!(retained.upgrade().is_some());
    drop(returned);
    assert!(retained.upgrade().is_none());
}

#[test]
fn pause_resume_and_queue_reuse_keep_cursor_and_steady_state_storage() {
    let (mut control, mut voice) = voice(44100);
    let capacity = voice.queue.capacity();
    let buffer = pcm();
    for _ in 0..20 {
        control.send(Operation::Queue(1, buffer.clone()));
        control.send(Operation::Play);
        voice.commands();
        assert_eq!(voice.sample(true), 0.75);
        control.send(Operation::Pause);
        voice.commands();
        assert_eq!(voice.sample(false), 0.0);
        control.send(Operation::Play);
        voice.commands();
        assert_eq!(voice.sample(false), 0.75);
        assert_eq!(voice.sample(true), 1.5);
        assert_eq!(voice.sample(false), 1.5);
        assert!(control.mailbox.returned.pop().unwrap().consumed);
        assert_eq!(voice.queue.capacity(), capacity);
    }
}

#[test]
fn device_interpolation_is_continuous_across_queued_buffers() {
    use crate::sound::mixer::types::Resample;

    let half_rate = |samples: &[i16], resample| {
        let mut buffer = MixerBuffer::new();
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        buffer.size = bytes.len() as u32;
        buffer.data = Some(bytes.into());
        buffer.sampsize = 4;
        buffer.low = 32768;
        buffer.org_freq = 22050;
        buffer.org_channels = 2;
        buffer.resample = resample;
        Arc::new(buffer)
    };
    let heard = |buffers: Vec<Arc<MixerBuffer>>| {
        let (mut control, mut voice) = voice(44100);
        for (handle, buffer) in buffers.into_iter().enumerate() {
            control.send(Operation::Queue(handle, buffer));
        }
        control.send(Operation::Play);
        voice.commands();
        (0..16)
            .map(|i| voice.sample(i % 2 == 0))
            .collect::<Vec<_>>()
    };
    let samples = [800, -100, 1600, -900, 400, -300, 3200, -700];
    for resample in [Resample::Linear, Resample::Cubic] {
        let whole = heard(vec![half_rate(&samples, resample)]);
        let split = heard(vec![
            half_rate(&samples[..4], resample),
            half_rate(&samples[4..], resample),
        ]);
        assert_eq!(split, whole, "{resample:?}");
        assert_ne!(whole[2], whole[0], "{resample:?} interpolates");
    }
}
