//! Which exception types an `except` edit changes (#20890).

use super::changed_types_missing;

#[test]
fn the_types_only_one_side_names_are_named() {
    for (old, new, edit, input) in [
        (
            "    except (ValueError, TypeError):",
            "    except ValueError:",
            "no longer names `TypeError`",
            "raise `TypeError` and",
        ),
        (
            "except ValueError as e:  # bad",
            "except (ValueError, json.JSONDecodeError) as e:",
            "now also names `json.JSONDecodeError`",
            "raise `json.JSONDecodeError` and",
        ),
        (
            "except KeyError:",
            "except IndexError:",
            "names `IndexError` instead of `KeyError`",
            "raise `KeyError` or `IndexError` and",
        ),
        (
            "except:",
            "except OSError:",
            "names `OSError` instead of `BaseException`",
            "raise `BaseException` or `OSError` and",
        ),
        (
            "except* (A, B,):",
            "except* A:",
            "no longer names `B`",
            "raise `B` and",
        ),
    ] {
        let text = changed_types_missing("f", old, new).unwrap_or_default();
        assert!(text.contains(edit) && text.contains(input), "{old}: {text}");
        assert!(text.contains("may keep reporting"), "{text}");
    }
}

#[test]
fn other_edits_and_computed_types_have_no_reading() {
    for (old, new) in [
        ("except ValueError:", "except ValueError as error:"),
        ("except (A, B):", "except (B, A):"),
        ("except ERRORS[0]:", "except ValueError:"),
        ("except (*ERRORS, A):", "except A:"),
        ("except ValueError: return 1", "except TypeError: return 1"),
        ("raise ValueError(x)", "except ValueError:"),
        ("exceptional(x):", "except A:"),
    ] {
        assert_eq!(changed_types_missing("f", old, new), None, "{old}");
    }
}
