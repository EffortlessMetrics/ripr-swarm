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
            "except (ValueError, shop.PriceError) as e:",
            "now also names `shop.PriceError`",
            "raise `shop.PriceError` and",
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
            "raise `BaseException` and",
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

/// #21981: `KeyError` is a `LookupError`, so both versions catch it.
#[test]
fn a_type_both_versions_catch_is_no_advice() {
    for (old, new, input) in [
        (
            "except KeyError:",
            "except LookupError:",
            "raise `LookupError` and",
        ),
        (
            "except Exception:",
            "except ValueError:",
            "raise `Exception` and",
        ),
        (
            "except (KeyError, TypeError):",
            "except LookupError:",
            "raise `TypeError` or `LookupError` and",
        ),
        (
            "except ShopError:",
            "except Exception:",
            "raise `Exception` and",
        ),
        (
            "except ShopError:",
            "except ValueError:",
            "raise `ShopError` or `ValueError` and",
        ),
        (
            "except UnicodeDecodeError:",
            "except ArithmeticError:",
            "raise `UnicodeDecodeError` or `ArithmeticError` and",
        ),
    ] {
        let text = changed_types_missing("f", old, new).unwrap_or_default();
        assert!(text.contains(input), "{old}: {text}");
    }
    for (old, new) in [
        ("except (OSError, IOError):", "except OSError:"),
        ("except OSError:", "except (OSError, FileNotFoundError):"),
        ("except IOError:", "except EnvironmentError:"),
        (
            "except ValueError as e:",
            "except (ValueError, json.JSONDecodeError) as e:",
        ),
        ("except:", "except BaseException:"),
    ] {
        let text = changed_types_missing("f", old, new);
        if old == "except:" {
            assert_eq!(text, None);
        } else {
            let text = text.unwrap_or_default();
            assert!(text.contains("may change nothing"), "{old}: {text}");
            assert!(!text.contains("Check that a test"), "{text}");
        }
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
