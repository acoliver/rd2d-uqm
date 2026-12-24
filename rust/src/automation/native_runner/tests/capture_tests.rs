use super::*;

#[test]
fn screenshot_publication_is_atomic_and_refuses_to_clobber() {
    let root = tempfile::tempdir().unwrap();
    let destination = root.path().join("stable.png");
    write_bytes_atomic_noclobber(&destination, b"first").unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"first");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
    assert!(!root.path().join("stable.png.tmp").exists());

    assert!(write_bytes_atomic_noclobber(&destination, b"second").is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"first");
    assert!(!root.path().join("stable.png.tmp").exists());
}

#[cfg(unix)]
#[test]
fn screenshot_publication_rejects_a_replaced_parent_directory() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let screenshots = root.path().join("screenshots");
    let retained = root.path().join("screenshots-retained");
    fs::create_dir(&screenshots).unwrap();
    fs::rename(&screenshots, &retained).unwrap();
    symlink(outside.path(), &screenshots).unwrap();

    let destination = screenshots.join("stable.png");
    assert!(write_bytes_atomic_noclobber(&destination, b"capture").is_err());
    assert!(!outside.path().join("stable.png").exists());
    assert!(!retained.join("stable.png").exists());
}

#[test]
fn native_capture_is_cropped_and_density_normalized_to_client_bounds() {
    use image::GenericImageView as _;

    let mut source = image::RgbaImage::from_pixel(6, 6, image::Rgba([1, 2, 3, 255]));
    for y in 2..6 {
        for x in 2..6 {
            source.put_pixel(x, y, image::Rgba([20, 40, 60, 255]));
        }
    }
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(source)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let os_bounds = NativeWindowBounds {
        x: 10,
        y: 20,
        width: 3,
        height: 3,
    };
    let client_bounds = NativeWindowBounds {
        x: 11,
        y: 21,
        width: 2,
        height: 2,
    };

    let normalized =
        normalize_native_capture(encoded.get_ref(), os_bounds, client_bounds, 64 * 1024).unwrap();
    let decoded =
        image::load_from_memory_with_format(&normalized, image::ImageFormat::Png).unwrap();
    assert_eq!(decoded.dimensions(), (2, 2));
    assert_eq!(decoded.to_rgba8().get_pixel(0, 0).0, [20, 40, 60, 255]);
}

#[test]
fn playable_screenshot_requires_a_material_scene_change() {
    fn png(image: image::RgbaImage) -> Vec<u8> {
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        encoded.into_inner()
    }

    let stable = image::RgbaImage::from_pixel(20, 20, image::Rgba([10, 20, 30, 255]));
    let mut noise = stable.clone();
    noise.put_pixel(0, 0, image::Rgba([255, 255, 255, 255]));
    let mut playable = stable.clone();
    for x in 0..4 {
        playable.put_pixel(x, 0, image::Rgba([200, 100, 50, 255]));
    }

    assert!(validate_playable_screenshot_difference(&png(stable.clone()), &png(stable)).is_err());
    assert!(validate_playable_screenshot_difference(
        &png(image::RgbaImage::from_pixel(
            20,
            20,
            image::Rgba([10, 20, 30, 255]),
        )),
        &png(noise),
    )
    .is_err());
    assert!(validate_playable_screenshot_difference(
        &png(image::RgbaImage::from_pixel(
            20,
            20,
            image::Rgba([10, 20, 30, 255]),
        )),
        &png(playable),
    )
    .is_ok());
}

#[test]
fn startup_binding_holds_the_first_frame_until_os_bounds_match_and_stays_strict() {
    let root = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let bounds = NativeWindowBounds {
        x: 80,
        y: 48,
        width: 1280,
        height: 960,
    };
    let nonce = "a".repeat(64);
    let prior = child_state(&nonce, 123, bounds, 0, 0, 0);
    let state = child_state(&nonce, 123, bounds, 1, 0, 0);
    let (mut session, mut identity) = final_publication_session(root.path(), &state, &prior);
    identity.start_time = "1234".to_string();
    session.proof = NativeWindowProof::new(
        native_identity(&identity, &nonce),
        bounds,
        acceptance_policy(),
    );
    let response = root.path().join("observer-response.json");
    let helper = root.path().join("observer.sh");
    fs::write(&helper, format!("cat '{}' > \"$5\"\n", response.display())).unwrap();
    let mut observer = observer_for_capture_helper_test(scratch.path(), helper, runtime_contract());
    let mut observed = ObservedNativeWindow {
        window_id: 44_504,
        os_bounds: bounds,
        visible: true,
        minimized: false,
    };
    let write_response = |observed| {
        fs::write(
            &response,
            serde_json::to_vec(&NativeObserverHelperResponse {
                schema: NATIVE_OBSERVER_HELPER_SCHEMA.to_string(),
                result: NativeObserverHelperResult::Observed(Ok(observed)),
            })
            .unwrap(),
        )
        .unwrap();
    };
    let ack = root.path().join("automation/native-window-ack.json");
    for os_bounds in [
        NativeWindowBounds {
            x: 82,
            y: 50,
            width: 1276,
            height: 956,
        },
        NativeWindowBounds {
            x: 79,
            y: 47,
            width: 1282,
            height: 962,
        },
    ] {
        observed.os_bounds = os_bounds;
        write_response(observed);
        session.observe(&identity, &mut observer).unwrap();
        assert_eq!(session.provisional_window_id, Some(observed.window_id));
        assert_eq!(session.proof.bound_window_id(), None);
        assert_eq!(session.first_visible_presentation, None);
        assert_eq!(session.last_presentation, 0);
        assert!(!ack.exists());
    }
    observed.os_bounds = bounds;
    write_response(observed);
    session.observe(&identity, &mut observer).unwrap();
    assert_eq!(session.proof.bound_window_id(), Some(observed.window_id));
    assert_eq!(session.first_visible_presentation, Some(1));
    assert_eq!(session.last_presentation, 1);
    let acknowledged_bytes = fs::read(&ack).unwrap();
    let acknowledgement: NativeWindowAck = serde_json::from_slice(&acknowledged_bytes).unwrap();
    assert_eq!(acknowledgement.committed_presentation, 1);

    let next = child_state(&nonce, 123, bounds, 121, 0, 0);
    fs::write(
        root.path().join("automation/native-window-state.json"),
        serde_json::to_vec(&next).unwrap(),
    )
    .unwrap();
    observed.os_bounds.width += 1;
    write_response(observed);
    let error = session.observe(&identity, &mut observer).unwrap_err();
    assert!(error.to_string().contains("BindingChanged"), "{error}");
    assert_eq!(session.last_presentation, 1);
    assert_eq!(fs::read(&ack).unwrap(), acknowledged_bytes);
}

#[test]
fn provisional_window_identity_survives_geometry_convergence() {
    let client_bounds = NativeWindowBounds {
        x: 80,
        y: 80,
        width: 1280,
        height: 960,
    };
    let mut provisional = None;
    let transitional = ObservedNativeWindow {
        window_id: 22_402,
        os_bounds: NativeWindowBounds {
            x: 321,
            y: 31,
            width: 1278,
            height: 990,
        },
        visible: true,
        minimized: false,
    };
    assert!(!bind_provisional_window(&mut provisional, &transitional, client_bounds).unwrap());
    assert_eq!(provisional, Some(transitional.window_id));

    let converged = ObservedNativeWindow {
        window_id: transitional.window_id,
        os_bounds: NativeWindowBounds {
            x: 80,
            y: 48,
            width: 1280,
            height: 992,
        },
        visible: true,
        minimized: false,
    };
    assert!(!bind_provisional_window(&mut provisional, &converged, client_bounds).unwrap());
    let outline = ObservedNativeWindow {
        os_bounds: NativeWindowBounds {
            x: 79,
            y: 79,
            width: 1282,
            height: 962,
        },
        ..converged
    };
    assert!(!bind_provisional_window(&mut provisional, &outline, client_bounds).unwrap());
    let converged = ObservedNativeWindow {
        os_bounds: client_bounds,
        ..converged
    };
    assert!(bind_provisional_window(&mut provisional, &converged, client_bounds).unwrap());

    let replacement = ObservedNativeWindow {
        window_id: converged.window_id + 1,
        ..converged
    };
    assert!(bind_provisional_window(&mut provisional, &replacement, client_bounds).is_err());
}

#[test]
fn post_capture_observation_rejects_visibility_identity_and_bounds_races() {
    let before = ObservedNativeWindow {
        window_id: 41,
        os_bounds: NativeWindowBounds {
            x: 10,
            y: 20,
            width: 640,
            height: 480,
        },
        visible: true,
        minimized: false,
    };
    assert!(NativeObservationSession::validate_post_capture_window(&before, &before).is_ok());

    let mut changed = before;
    changed.minimized = true;
    assert!(NativeObservationSession::validate_post_capture_window(&before, &changed).is_err());
    changed = before;
    changed.window_id += 1;
    assert!(NativeObservationSession::validate_post_capture_window(&before, &changed).is_err());
    changed = before;
    changed.os_bounds.width += 1;
    assert!(NativeObservationSession::validate_post_capture_window(&before, &changed).is_err());
}
