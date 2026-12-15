use super::*;
use std::collections::VecDeque;
#[cfg(target_os = "linux")]
use std::time::Duration;

const EXPECTED: NativeWindowBounds = NativeWindowBounds {
    x: 320,
    y: 240,
    width: 640,
    height: 480,
};
const PID: u32 = 24;
const XID: u32 = 0x200008;
const DISCOVERY: &str = "2097160\n";
const OWNER: &str = "_NET_WM_PID(CARDINAL) = 24\n";
const INFO: &str = "\nxwininfo: Window id: 0x200008 \"UQM\"\n\n  Absolute upper-left X:  320\n  Absolute upper-left Y:  240\n  Width: 640\n  Height: 480\n  Map State: IsViewable\n";
const PNG: &str = "\r\n\x1a\n";

fn sequence() -> VecDeque<(&'static str, Vec<u8>)> {
    [
        ("xdotool", DISCOVERY),
        ("xprop", OWNER),
        ("xwininfo", INFO),
        ("import", PNG),
        ("xdotool", DISCOVERY),
        ("xprop", OWNER),
        ("xwininfo", INFO),
    ]
    .into_iter()
    .map(|(name, text)| {
        if name == "import" {
            (name, [b"\x89PNG", text.as_bytes()].concat())
        } else {
            (name, text.as_bytes().to_vec())
        }
    })
    .collect()
}

fn drive(mut outputs: VecDeque<(&str, Vec<u8>)>) -> Result<X11Capture, String> {
    capture_with(PID, EXPECTED, 1024, |program, args, limit| {
        let (name, response) = outputs.pop_front().unwrap();
        assert_eq!(name, program);
        if name == "import" {
            assert_eq!(args, ["-window", "0x200008", "png:-"]);
            assert_eq!(limit, 1024);
        }
        Ok(response)
    })
}

#[test]
fn captures_one_window_and_revalidates_identity() {
    let captured = drive(sequence()).unwrap();
    assert_eq!(
        captured.window,
        X11Window {
            pid: PID,
            xid: XID,
            bounds: EXPECTED
        }
    );
    assert_eq!(captured.png, b"\x89PNG\r\n\x1a\n");
}

#[test]
fn rejects_wrong_or_malformed_owner_and_ambiguous_discovery() {
    for (index, response) in [
        (0, "2097160\n2097162\n"),
        (1, "_NET_WM_PID(CARDINAL) = 25\n"),
        (1, "_NET_WM_PID(STRING) = 24\n"),
        (1, "_NET_WM_PID(CARDINAL) = 24, 25\n"),
        (5, "_NET_WM_PID(CARDINAL) = 25\n"),
    ] {
        let mut outputs = sequence();
        outputs[index].1 = response.as_bytes().to_vec();
        assert!(
            drive(outputs).is_err(),
            "accepted {response:?} at call {index}"
        );
    }
}

#[test]
fn rejects_changed_geometry_hidden_window_and_invalid_id() {
    for (index, needle, replacement) in [
        (2, "Width: 640", "Width: 628"),
        (
            6,
            "Absolute upper-left X:  320",
            "Absolute upper-left X:  -12",
        ),
        (6, "Width: 640", "Width: 628"),
        (6, "IsViewable", "IsUnMapped"),
        (6, "0x200008", "0x200010"),
        (6, "Width: 640", "Width: 640\n  Width: 640"),
    ] {
        let mut outputs = sequence();
        outputs[index].1 = INFO.replace(needle, replacement).into_bytes();
        assert!(
            drive(outputs).is_err(),
            "accepted {replacement:?} at call {index}"
        );
    }
}

#[test]
fn rejects_non_png_and_propagates_capture_failure() {
    let mut outputs = sequence();
    outputs[3].1 = b"not a PNG".to_vec();
    assert!(drive(outputs).is_err());
    let mut outputs = sequence();
    let result = capture_with(PID, EXPECTED, 1024, |name, _, _| {
        if name == "import" {
            Err("import timeout".into())
        } else {
            Ok(outputs.pop_front().unwrap().1)
        }
    });
    assert_eq!(result.err().unwrap(), "import timeout");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_tool_process_respects_output_and_time_budgets() {
    let budget = Instant::now() + Duration::from_secs(3);
    assert_eq!(
        bounded_output("printf", &["abc"], 3, budget).unwrap(),
        b"abc"
    );
    assert!(bounded_output("printf", &["abcd"], 3, budget)
        .unwrap_err()
        .contains("output budget"));
    let budget = Instant::now() + Duration::from_millis(100);
    assert!(bounded_output("sleep", &["10"], 16, budget).is_err());
    assert!(budget.elapsed() < Duration::from_secs(2));
}
