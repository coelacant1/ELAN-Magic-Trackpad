use pad_service::diag::{DiagCommand, parse};

#[test]
fn parses_commands_and_defaults() {
    let register = DiagCommand::ReadRegister { reg: 0x102, len: 2 };
    assert_eq!(parse("r 0x0102"), Some(register));
    let feature = DiagCommand::GetFeature { id: 6, len: 256 };
    assert_eq!(parse("g 6 256"), Some(feature));
    assert_eq!(parse("raw on"), Some(DiagCommand::RawDump(true)));
    assert_eq!(parse("power off"), Some(DiagCommand::Power { on: false }));
    let latency = DiagCommand::Latency { high: true };
    assert_eq!(parse("latency high"), Some(latency));
    let sweep = DiagCommand::Sweep {
        start: 0x100,
        end: 0x5FF,
    };
    assert_eq!(parse("sweep"), Some(sweep));
    let tunnel = DiagCommand::TunnelRead {
        start: 0x102,
        end: 0x102,
    };
    assert_eq!(parse("t 0x0102"), Some(tunnel));
    let native = |value, tunnel| Some(DiagCommand::Native { value, tunnel });
    assert_eq!(parse("native tunnel 0x21"), native(0x21, true));
    assert_eq!(parse("native on"), native(1, false));
    assert_eq!(parse("native off"), Some(DiagCommand::NativeOff));
}

#[test]
fn parses_byte_lists_and_watch_registers() {
    let Some(DiagCommand::WriteRaw { data }) = parse("w 05 00 01 08") else {
        panic!("expected a raw write");
    };
    assert_eq!(data, [5, 0, 1, 8]);
    let watch = |line| match parse(line) {
        Some(DiagCommand::Watch { secs, regs }) => (secs, regs.to_vec()),
        other => panic!("expected a watch, got {other:?}"),
    };
    let live = vec![0x030A, 0x030C, 0x030D, 0x032D, 0x0331];
    assert_eq!(watch("watch"), (15, live.clone()));
    assert_eq!(watch("watch 500"), (120, live));
    assert_eq!(watch("watch 5 0x0308 0x0319"), (5, vec![0x0308, 0x0319]));
}

#[test]
fn rejects_malformed_and_out_of_range_arguments() {
    let firmware_page_write_by_truncation = "s 0x10B 00";
    let rejected = [
        firmware_page_write_by_truncation,
        "r 0x10000",
        "r 0x100 two",
        "g 256",
        "w",
        "w 100",
        "t",
        "sweep 0x100 0x10000",
        "watch soon",
        "watch 5 0x10000",
        "watch 1 1 2 3 4 5 6 7 8 9",
        "raw loud",
        "latency fast",
        "native on 0x10000",
        "bogus",
        "",
    ];
    for line in rejected {
        assert_eq!(parse(line), None, "{line}");
    }
}
