use ikemen_air::{read_anim_frame, AnimationTable, TT_ADD, TT_NONE, TT_SUB, TT_SUBADD};

#[test]
fn frame_requires_a_digit_or_dash_prefix() {
    let (frame, err) = read_anim_frame("loopstart");
    assert!(frame.is_none() && err.is_none());
}

#[test]
fn frame_requires_five_fields() {
    let (frame, err) = read_anim_frame("1,2,3");
    assert!(frame.is_none());
    assert_eq!(err.as_deref(), Some("Invalid animation element definition"));
}

#[test]
fn parses_required_fields_and_defaults() {
    let (frame, err) = read_anim_frame("5000, 10, -3, 4, 6");
    assert!(err.is_none());
    let f = frame.unwrap();
    assert_eq!(
        (f.group, f.number, f.xoffset, f.yoffset, f.time),
        (5000, 10, -3, 4, 6)
    );
    assert_eq!(f.trans_type, TT_NONE);
    assert_eq!((f.src_alpha, f.dst_alpha), (255, 0));
    assert_eq!((f.hscale, f.vscale), (1, 1));
    assert_eq!((f.xscale, f.yscale, f.angle), (1.0, 1.0, 0.0));
}

#[test]
fn flip_flags_negate_the_axis_and_offset() {
    let (frame, err) = read_anim_frame("0,0, 4, 5, 3, HV");
    assert!(err.is_none());
    let f = frame.unwrap();
    assert_eq!((f.hscale, f.vscale), (-1, -1));
    assert_eq!((f.xoffset, f.yoffset), (-4, -5));

    let (_, err) = read_anim_frame("0,0,0,0,1,X");
    assert_eq!(
        err.as_deref(),
        Some("Invalid animation element flip flag: X")
    );
}

#[test]
fn blend_modes_follow_mugen_rules() {
    let cases: [(&str, i32, u8, u8); 6] = [
        ("1,2,0,0,5,,A", TT_ADD, 255, 255),
        ("1,2,0,0,5,,a1", TT_ADD, 255, 128),
        ("1,2,0,0,5,,S", TT_SUB, 255, 255),
        ("1,2,0,0,5,,AS128d64", TT_ADD, 128, 64),
        ("1,2,0,0,5,,SA", TT_SUBADD, 255, 255),
        ("1,2,0,0,5,,SS200", TT_SUB, 200, 255),
    ];
    for (line, tt, src, dst) in cases {
        let (frame, err) = read_anim_frame(line);
        assert!(err.is_none(), "{line}: {err:?}");
        let f = frame.unwrap();
        assert_eq!(
            (f.trans_type, f.src_alpha, f.dst_alpha),
            (tt, src, dst),
            "{line}"
        );
    }
    let (_, err) = read_anim_frame("1,2,0,0,5,,ZZZ");
    assert_eq!(
        err.as_deref(),
        Some("Invalid animation element transparency: zzz")
    );
}

#[test]
fn scales_and_angle_parse_like_atof() {
    let (frame, err) = read_anim_frame("1,2,0,0,5,,,2.5,0.5,90");
    assert!(err.is_none());
    let f = frame.unwrap();
    assert_eq!((f.xscale, f.yscale, f.angle), (2.5, 0.5, 90.0));

    let (_, err) = read_anim_frame("1,2,0,0,5,,,abc");
    assert_eq!(
        err.as_deref(),
        Some("Invalid animation element x-scale: abc")
    );
}

#[test]
fn parses_repo_common_air_and_resolves_copy_actions() {
    let text = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../data/common.air"
    ));
    let (table, warnings) = AnimationTable::from_text("data/common.air", text, true);
    assert!(warnings.is_empty(), "{warnings:?}");
    // Copy actions 100 and 105 point at missing actions, so only 5300 remains.
    assert_eq!(table.anims.keys().copied().collect::<Vec<_>>(), vec![5300]);
    let anim = table.get(5300).unwrap();
    assert_eq!(anim.frames.len(), 6);
    assert_eq!(anim.loopstart, 0);
    assert_eq!(anim.totaltime, 36);
    assert_eq!(anim.looptime, 36);
    assert_eq!(anim.prelooptime, 0);
    let f0 = &anim.frames[0];
    assert_eq!(f0.clsn2, vec![[-16.0, -80.0, 16.0, 0.0]]);
    assert_eq!(anim.frames[3].hscale, -1);
    assert_eq!((anim.frames[3].group, anim.frames[3].number), (5000, 0));
}

#[test]
fn loopstart_splits_preloop_time() {
    let text = "[Begin Action 1]\n0,0, 0,0, 2\nloopstart\n0,1, 0,0, 4\n0,2, 0,0, 3\n";
    let (table, _) = AnimationTable::from_text("t.air", text, false);
    let a = table.get(1).unwrap();
    assert_eq!(a.loopstart, 1);
    assert_eq!((a.totaltime, a.prelooptime, a.looptime), (9, 2, 7));
    assert_eq!(a.frames[1].clsn2.len(), 0);
}

#[test]
fn copy_action_chains_resolve() {
    let text = "\
[Begin Action 10]
0,0, 0,0, 1
[Begin Action 20]
Copy Action 10
[Begin Action 30]
Copy Action 20
[Begin Action 40]
Copy Action 999
";
    let (table, _) = AnimationTable::from_text("t.air", text, false);
    assert!(table.get(40).is_none());
    assert_eq!(table.get(20).unwrap().frames.len(), 1);
    assert_eq!(table.get(30).unwrap().frames.len(), 1);
    assert_eq!(table.get(30).unwrap().copy_action, -1);
}

#[test]
fn empty_action_takes_the_next_action_in_file() {
    let text = "[Begin Action 1]\n[Begin Action 2]\n0,0, 0,0, 3\n";
    let (table, _) = AnimationTable::from_text("t.air", text, false);
    assert_eq!(table.get(1).unwrap().frames.len(), 1);
    assert_eq!(table.get(1).unwrap().totaltime, 3);
}
