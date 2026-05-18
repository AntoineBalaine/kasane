use kasane_lpr_protocol::*;
use proptest::prelude::*;

fn arb_side() -> impl Strategy<Value = Side> {
    prop_oneof![Just(Side::Old), Just(Side::New)]
}

fn arb_thread_state() -> impl Strategy<Value = ThreadState> {
    prop_oneof![Just(ThreadState::Resolved), Just(ThreadState::Unresolved)]
}

fn arb_export_scope() -> impl Strategy<Value = ExportScope> {
    prop_oneof![
        Just(ExportScope::Session),
        any::<String>().prop_map(|p| ExportScope::File { path: p }),
        any::<String>().prop_map(|t| ExportScope::Thread { thread_id: t }),
    ]
}

fn arb_request() -> impl Strategy<Value = Request> {
    prop_oneof![
        (any::<String>(), any::<Option<String>>())
            .prop_map(|(b, c)| Request::SessionStart { base: b, compare: c }),
        Just(Request::SessionList),
        any::<String>().prop_map(|id| Request::SessionActivate { id }),
        any::<String>().prop_map(|id| Request::SessionDelete { id }),
        Just(Request::SessionInfo),
        Just(Request::FileList),
        (any::<String>(), any::<bool>()).prop_map(|(p, r)| Request::FileMarkReviewed {
            path: p,
            reviewed: r,
        }),
        any::<String>().prop_map(|p| Request::BaseFileContent { path: p }),
        (
            any::<String>(),
            any::<u32>(),
            any::<u32>(),
            arb_side(),
            any::<String>(),
        )
            .prop_map(|(f, s, e, side, b)| Request::ThreadCreate {
                file: f,
                start_line: s,
                end_line: e,
                side,
                body: b,
            }),
        (any::<String>(), any::<String>()).prop_map(|(t, b)| Request::ThreadEdit {
            thread_id: t,
            body: b,
        }),
        (any::<String>(), any::<bool>()).prop_map(|(t, r)| Request::ThreadResolve {
            thread_id: t,
            resolved: r,
        }),
        any::<String>().prop_map(|t| Request::ThreadDelete { thread_id: t }),
        (
            proptest::option::of(any::<String>()),
            proptest::option::of(arb_thread_state()),
        )
            .prop_map(|(f, s)| Request::ThreadList { file: f, state: s }),
        arb_export_scope().prop_map(|s| Request::ExportMarkdown { scope: s }),
        arb_export_scope().prop_map(|s| Request::ExportJson { scope: s }),
    ]
}

fn arb_response() -> impl Strategy<Value = Response> {
    // Skip Data — serde_json::Value isn't Arbitrary; cover by example test below.
    prop_oneof![
        Just(Response::Ok),
        any::<String>().prop_map(|c| Response::KakScript { commands: c }),
        any::<String>().prop_map(|m| Response::Error { message: m }),
    ]
}

proptest! {
    #[test]
    fn request_roundtrip(r in arb_request()) {
        let encoded = encode_request(&r).unwrap();
        let decoded = decode_request(&encoded).unwrap();
        prop_assert_eq!(decoded, r);
    }

    #[test]
    fn response_roundtrip(r in arb_response()) {
        let encoded = encode_response(&r).unwrap();
        let decoded = decode_response(&encoded).unwrap();
        prop_assert_eq!(decoded, r);
    }
}

#[test]
fn snapshot_session_start() {
    let r = Request::SessionStart {
        base: "main".into(),
        compare: Some("feature/foo".into()),
    };
    insta::assert_json_snapshot!(r);
}

#[test]
fn snapshot_thread_create() {
    let r = Request::ThreadCreate {
        file: "src/foo.rs".into(),
        start_line: 42,
        end_line: 42,
        side: Side::New,
        body: "look here".into(),
    };
    insta::assert_json_snapshot!(r);
}

#[test]
fn snapshot_data_response() {
    let r = Response::Data {
        json: serde_json::json!({
            "active_session": "uuid-1",
            "threads_by_file": {
                "src/foo.rs": [
                    {
                        "id": "uuid-2",
                        "start_line": 42,
                        "end_line": 42,
                        "side": "new",
                        "state": "unresolved",
                        "body_preview": "look here",
                        "comment_count": 1
                    }
                ]
            }
        }),
    };
    insta::assert_json_snapshot!(r);
}
