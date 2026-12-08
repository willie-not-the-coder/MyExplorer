# MyExplorer build status — Patch16

Patch16 is based on the exact Patch15 source archive supplied for the failed Windows build. It fixes `file_paste_shortcut_tests::keydown_and_paste_event_are_coalesced_into_one_request`: the file-paste filter now consumes both the physical Ctrl/Command+V keydown and the paired synthesized egui `Event::Paste` event. A Paste-only platform event remains supported. Repeated keydowns (and paired Paste events) are consumed without a second transfer; Ctrl+Shift+V, Alt+V and text-editor-focused input remain outside this capture path.

The Patch15 MyExplorer-only material engine and prior feature set are retained unchanged.

Source verification in the preparation environment: `python3 scripts/verify-source.py` — **234 checks passed**; `python3 -m py_compile scripts/verify-source.py` — passed; ZIP integrity and clean-baseline patch reproduction are checked in the Patch16 verification report.

This container has no `cargo` or `rustc`, and no Windows GNU toolchain. The supplied Patch15 test log reports 51 passed, 1 failed and 4 ignored. Patch16 contains the targeted fix and regression coverage, but its Rust test suite and Windows binary compilation have **not** been executed in this container. Run the existing `.github/workflows/build.yml` Windows workflow before using a compiled executable.
