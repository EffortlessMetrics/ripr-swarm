#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::perl"))]
use super::*;

const OWNER: &str = "owner:lib/Shop/Pricing.pm:sub:Shop::Pricing::tier_label:473-612";

fn input(observable: &str, expression: &str) -> BoundaryInput {
    boundary_input_for(observable, OWNER, [expression])
}

#[test]
fn far_inputs_are_not_on_the_threshold() {
    assert_eq!(
        input(
            "'gold' if 1000 <= $points",
            "is(Shop::Pricing::tier_label(2000), 'gold', 'big spenders are gold')"
        ),
        BoundaryInput::Unestablished
    );
    assert_eq!(
        input("$points >= 1000", "is(tier_label(10), 'bronze')"),
        BoundaryInput::Unestablished
    );
}

#[test]
fn a_literal_input_equal_to_the_threshold_is_on_it() {
    for (observable, expression) in [
        ("'gold' if 1000 <= $points", "is(tier_label(1000), 'gold')"),
        (
            "$points >= 1000",
            "is(Shop::Pricing::tier_label(1_000), 'gold')",
        ),
        ("$amount < 25", "is(tier_label(undef, 25), 5, 'mid')"),
        ("$n > -5", "is(Shop::Pricing->tier_label(-5), 1)"),
        ("$a lt 7", "is(tier_label( 7 ), 1)"),
    ] {
        assert_eq!(
            input(observable, expression),
            BoundaryInput::OnThreshold,
            "{observable} / {expression}"
        );
    }
}

#[test]
fn only_a_literal_beside_the_operator_is_a_threshold() {
    // 5 and 10 are branch values, not comparison operands.
    assert_eq!(
        input("$amount >= 100 ? 5 : 10", "is(tier_label(5), 5)"),
        BoundaryInput::Unestablished
    );
    // The expected value, a message and a nested call are not inputs.
    for expression in [
        "is(tier_label(2000), 1000, 'gold')",
        "is(tier_label('1000'), 1)",
        "is(tier_label(helper(1000)), 1)",
        "is(tier_label($x), 1) # 1000",
        "is(other_label(1000), 1)",
        "is(retier_label(1000), 1)",
        "is(Other::Pkg::tier_label(1000), 1)",
        "is($tier_label(1000), 1)",
        "is($obj->tier_label(1000), 1)",
        "is(Other->tier_label(1000), 1)",
    ] {
        assert_eq!(
            input("$points >= 1000", expression),
            BoundaryInput::Unestablished,
            "{expression}"
        );
    }
}

#[test]
fn any_exact_oracle_of_the_test_may_supply_the_threshold_input() {
    assert_eq!(
        boundary_input_for(
            "5  if $amount < 25",
            "owner:lib/App/Discount.pm:sub:App::Discount::discount:51-174",
            [
                "is(App::Discount::discount(undef, 5), 0, 'low')",
                "is(App::Discount::discount(undef, 25), 5, 'mid')",
            ]
        ),
        BoundaryInput::OnThreshold
    );
    assert_eq!(
        boundary_input_for(
            "5  if $amount < 25",
            "owner:lib/App/Discount.pm:sub:App::Discount::discount:51-174",
            ["is(Other::Mod::discount(undef, 25), 5, 'mid')"]
        ),
        BoundaryInput::Unestablished
    );
}

#[test]
fn non_comparisons_are_left_to_sink_alignment() {
    for observable in [
        "$amount * 0.9",
        "$obj->total",
        "{ lt => 1 }",
        "$h{gt}",
        "$a eq $b",
        "$a == 100",
    ] {
        assert_eq!(
            input(observable, "is(tier_label(100), 1)"),
            BoundaryInput::NotAComparison,
            "{observable}"
        );
    }
}

#[test]
fn the_older_owner_id_spelling_names_the_sub() {
    assert_eq!(
        boundary_input_for(
            "$n >= 100",
            "perl:lib/My/App.pm::My::App::discount",
            ["is(discount(100), 10)"]
        ),
        BoundaryInput::OnThreshold
    );
}

#[test]
fn an_owner_without_a_recoverable_sub_name_establishes_nothing() {
    for owner in [
        "owner:lib/A.pm:package:A:0-21",
        "owner:lib/A.pm:sub:A::f:x-9",
        "perl:lib/A.pm",
        "",
    ] {
        assert_eq!(
            boundary_input_for("$n >= 1000", owner, ["is(f(1000), 1)"]),
            BoundaryInput::Unestablished,
            "{owner}"
        );
    }
}

#[test]
fn a_call_inside_a_string_or_comment_is_not_an_input() {
    for expression in [
        "is(tier_label(2000), 'gold', 'tier_label(1000) is gold')",
        "is(tier_label(2000), \"gold\", \"tier_label(1000) is gold\")",
        "is(tier_label(2000), 'gold') # tier_label(1000)",
        "is(tier_label(2000), q(tier_label(1000)))",
        "is(tier_label(2000), qq{tier_label(1000)})",
        "is(tier_label(2000), 'it\\'s tier_label(1000)')",
        "is(tier_label(2000), 'unterminated tier_label(1000)",
    ] {
        assert_eq!(
            input("$points >= 1000", expression),
            BoundaryInput::Unestablished,
            "{expression}"
        );
    }
    // Controls: a real call next to a string or comment still counts, and
    // `$#` is not a comment.
    for expression in [
        "is(tier_label(1000), 'gold', 'tier_label(5)') # note",
        "is(tier_label(1000), $#items)",
        "is('x', tier_label(1000))",
    ] {
        assert_eq!(
            input("$points >= 1000", expression),
            BoundaryInput::OnThreshold,
            "{expression}"
        );
    }
}

#[test]
fn a_literal_inside_a_larger_operand_is_not_a_threshold() {
    // The 1, 10 and 100 are parts of arithmetic operands.
    for (observable, argument) in [
        ("$count + 1 > 10", 1),
        ("$x > 10 + $y", 10),
        ("$total / 100 >= 5", 100),
        ("$a - 3 < $b", 3),
        ("$a * 2 lt $b", 2),
        ("$a > 7 . $b", 7),
        ("$a > 4 ** 2", 4),
    ] {
        assert_eq!(
            input(observable, &format!("is(tier_label({argument}), 1)")),
            BoundaryInput::Unestablished,
            "{observable}"
        );
    }
    // A whole side stays a threshold, even beside an arithmetic other side.
    for (observable, argument) in [
        ("$count + 1 > 10", 10),
        ("$total / 100 >= 5", 5),
        ("10 < $x", 10),
        ("$x < -3", -3),
        ("($x) >= 100", 100),
        ("$ok && $x > 100 ? 1 : 2", 100),
    ] {
        assert_eq!(
            input(observable, &format!("is(tier_label({argument}), 1)")),
            BoundaryInput::OnThreshold,
            "{observable}"
        );
    }
}

#[test]
fn a_second_ordering_comparison_withholds_every_threshold() {
    // 5 only hits `$a > 5`; which comparison changed is unknown.
    for observable in ["$a > 5 && $b < 100", "$x lt 3 || $y >= 9"] {
        assert_eq!(
            input(observable, "is(tier_label(5), 1)"),
            BoundaryInput::Unestablished,
            "{observable}"
        );
        assert_eq!(
            input(observable, "is(tier_label(100), 1)"),
            BoundaryInput::Unestablished,
            "{observable}"
        );
    }
}

#[test]
fn each_remaining_leak_withholds_on_its_own() {
    // A: the owner called on the expected side as well.
    assert_eq!(
        input("$x > 5", "is(tier_label(2000), tier_label(5), 'msg')"),
        BoundaryInput::Unestablished
    );
    // C: a bitwise neighbour, on either side.
    for observable in [
        "$x > 5 | 3",
        "$x > 5 ^ 3",
        "$x > 5 & 3",
        "3 | 5 < $x",
        "$m ^ 5 < $x",
    ] {
        assert_eq!(
            input(observable, "is(tier_label(5), 1)"),
            BoundaryInput::Unestablished,
            "{observable}"
        );
    }
    // D: a repetition operator before the literal.
    assert_eq!(
        input("$s x 3 > 100", "is(tier_label(3), 1)"),
        BoundaryInput::Unestablished
    );
    // E: command and quote-like forms that run or build text.
    for expression in [
        "is(qx(tier_label(5)), 1)",
        "is(qx,tier_label(5),, 1)",
        "is(`tier_label(5)`, 1)",
        "is(1, $\" . \"tier_label(5)\")",
        "is(1, $' . 'tier_label(5)')",
    ] {
        assert_eq!(
            input("$x >= 5", expression),
            BoundaryInput::Unestablished,
            "{expression}"
        );
    }
    // Controls: `&&` and `||` conditions and a single owner call keep the read.
    for (observable, expression) in [
        ("$ok && $x > 5 || $y", "is(tier_label(5), 1)"),
        ("$x > 5 && $ok", "is(tier_label(5), 1)"),
        ("$b > -5", "is(tier_label(-5), 1)"),
        ("$x >= 5", "is(tier_label(5), $x, $s x 3)"),
    ] {
        assert_eq!(
            input(observable, expression),
            BoundaryInput::OnThreshold,
            "{observable}"
        );
    }
}

#[test]
fn method_receiver_and_interpolated_duplicate_calls_withhold() {
    // Item 1 (#11394): the duplicate guard counted only qualifier-matching
    // owner calls, so a method on a variable plus a bare call still read
    // OnThreshold, as did a call inside `"@{[ ... ]}"`.
    assert_eq!(
        input("$x > 5", "is($o->tier_label(2000), tier_label(5))"),
        BoundaryInput::Unestablished
    );
    assert_eq!(
        input("$x > 5", r#"is("@{[ tier_label(2000) ]}", tier_label(5))"#),
        BoundaryInput::Unestablished
    );
    // A differently named method is not a second `tier_label(`.
    assert_eq!(
        input("$x > 5", "is($o->other_label(2000), tier_label(5))"),
        BoundaryInput::OnThreshold
    );
}

#[test]
fn repetition_x_glued_to_digits_withholds() {
    // Item 2 (#11394): `5 x3` lexes as `x 3`, but the after-operand scan
    // only rejected `x` when the next character was not a word.
    assert_eq!(
        input("$x > 5 x3", "is(tier_label(5), 1)"),
        BoundaryInput::Unestablished
    );
}

#[test]
fn quote_like_word_character_delimiter_withholds() {
    // Item 3 (#11394): `q`/`qq`/`qw` plus whitespace plus a word-character
    // delimiter is neither masked nor already in the unparsed denylist.
    assert_eq!(
        input("$x > 5", "is(q x tier_label(5) x, 1)"),
        BoundaryInput::Unestablished
    );
    assert_eq!(
        input("$x > 5", "is(qq x tier_label(5) x, 1)"),
        BoundaryInput::Unestablished
    );
    assert_eq!(
        input("$x > 5", "is(qw x tier_label(5) x, 1)"),
        BoundaryInput::Unestablished
    );
}

#[test]
fn extra_literal_argument_or_call_side_withholds() {
    // Item 4 (#11394): argument position is not known, so a second numeric
    // literal in the owner call, or a call on the compared side, cannot
    // establish the threshold.
    assert_eq!(
        input("$p >= 100", "is(tier_label(5, 100), 1)"),
        BoundaryInput::Unestablished
    );
    assert_eq!(
        input("length($s) < 5", "is(tier_label(5), 1)"),
        BoundaryInput::Unestablished
    );
    assert_eq!(
        input("5 < length($s)", "is(tier_label(5), 1)"),
        BoundaryInput::Unestablished
    );
    // A call in a sibling conjunct is not the compared operand.
    assert_eq!(
        input("foo(1) && $x > 5", "is(tier_label(5), 1)"),
        BoundaryInput::OnThreshold
    );
    assert_eq!(
        input("$x > 5 && foo(1)", "is(tier_label(5), 1)"),
        BoundaryInput::OnThreshold
    );
    assert_eq!(
        input("($x) >= 100", "is(tier_label(100), 1)"),
        BoundaryInput::OnThreshold
    );
    assert_eq!(
        input("$amount < 25", "is(tier_label(undef, 25), 5, 'mid')"),
        BoundaryInput::OnThreshold
    );
}

#[test]
fn comparison_inside_observable_string_withholds() {
    // Item 5 (#11394): a `>` inside a quoted observable is not a changed
    // ordering comparison. Clearing it must stay Unestablished (not
    // NotAComparison), so sink alignment cannot take the row.
    assert_eq!(
        input("$x == 3 ? 'a > 5' : 0", "is(tier_label(5), 1)"),
        BoundaryInput::Unestablished
    );
    assert_eq!(
        input("'gold' if 1000 <= $points", "is(tier_label(1000), 'gold')"),
        BoundaryInput::OnThreshold
    );
}

#[test]
fn each_unparsed_construct_withholds_the_owner_call_on_its_own() {
    // A real far call plus 1000 only inside a non-call span; none of
    // these has `=~`, so each branch of the guard stands alone.
    for expression in [
        "is(1, 1); grep /tier_label(1000)/, @x",
        "is(1, 1); split /tier_label(1000)/, $x",
        "is(1, 1); my @l = map { m/tier_label(1000)/ } @x",
        "is(1, 1); $v ? 1 :s/a/tier_label(1000)/",
        "is(1, 1); {m,tier_label(1000),}",
        "is(1, 1); $v ? 1 :s,a,tier_label(1000),",
        "is(1, 1); s=a=tier_label(1000)=",
        "is(1, 1); y;a;tier_label(1000);",
        "is(1, 1); qq^tier_label(1000)^",
        "is(1, 1); q,tier_label(1000),",
        "is(1, <<EOT)\ntier_label(1000)\nEOT",
        "is(1, << \"EOT\")\ntier_label(1000)\nEOT",
        "is(1, <<'EOT')\ntier_label(1000)\nEOT",
        "is(1, <<~EOT)\ntier_label(1000)\nEOT",
        "is(1, 1) =~ tier_label(1000)",
        "is(1, 1) !~ tier_label(1000)",
    ] {
        assert_eq!(
            input("$points >= 1000", expression),
            BoundaryInput::Unestablished,
            "{expression}"
        );
    }
    // Each quote-like word on its own, with a delimiter the quote mask
    // does not know, so only the word list can withhold it.
    for word in ["q", "qq", "qw", "qr", "m", "s", "tr", "y"] {
        let expression = format!("is(1, 1); {word};tier_label(1000);");
        assert_eq!(
            input("$points >= 1000", &expression),
            BoundaryInput::Unestablished,
            "{expression}"
        );
        let spaced = format!("is(1, 1); {word} ,tier_label(1000),");
        assert_eq!(
            input("$points >= 1000", &spaced),
            BoundaryInput::Unestablished,
            "{spaced}"
        );
    }
    // Controls: names that merely look like the words keep the read.
    for expression in [
        "is(tier_label(1000), $s, $y, $m, $q, $tr)",
        "is(tier_label(1000), $h{s}, $obj->y, $obj->s(1), $obj ->m)",
        "is(tier_label(1000), { s => 1, y => 2, m => 3 }, {s})",
        "is(tier_label(1000), tests(1), ms(1), sy(1), $x <=> $y, 1 << 2)",
    ] {
        assert_eq!(
            input("$points >= 1000", expression),
            BoundaryInput::OnThreshold,
            "{expression}"
        );
    }
}

#[test]
fn a_call_inside_a_regex_or_heredoc_is_not_an_input() {
    for expression in [
        "like($s, qr/tier_label(1000)/)",
        "ok($s =~ m{tier_label(1000)})",
        "is(tier_label(2000),1,'x'); $s =~ s/a/tier_label(1000)/",
        "is(tier_label(2000), 1); $s !~ /tier_label(1000)/",
        "like($s, qr/it's/), is(tier_label(1000),'a','x')",
        "like($s, qr/it's/), is(tier_label(2000),'a','tier_label(1000)')",
        "is(tier_label(1000), <<EOT)\nbody\nEOT",
        "is(tier_label(1000), <<\"EOT\")\nbody\nEOT",
        "is(tier_label(1000), <<~EOT)\nbody\nEOT",
        "is(tier_label(2000), 1); ($t = $u) =~ tr/a/b/; tier_label(1000)",
    ] {
        assert_eq!(
            input("$points >= 1000", expression),
            BoundaryInput::Unestablished,
            "{expression}"
        );
    }
    assert_eq!(
        input(
            "$p >= 100",
            "is(tier_label(5), <<EOT)\ntier_label(100)\nEOT"
        ),
        BoundaryInput::Unestablished
    );
    // Controls: `s`, `m`, `y`, `tr` as variables, hash keys, methods or
    // inside longer words are not pattern operators.
    for expression in [
        "is(tier_label(1000), $s, $y, $m)",
        "is(tier_label(1000), { s => 1, y => 2, m => 3 })",
        "is(tier_label(1000), $h{s}, $obj->y, $obj->s(1))",
        "is(tier_label(1000), 'gold', 'tr is a word')",
        "is(tier_label(1000), 1 << 2)",
    ] {
        assert_eq!(
            input("$points >= 1000", expression),
            BoundaryInput::OnThreshold,
            "{expression}"
        );
    }
}

#[test]
fn a_minus_after_an_operand_is_subtraction_not_a_sign() {
    for observable in [
        "$a -5 < $b",
        "$a - 5 < $b",
        "$f(1) -5 < $b",
        "$a[0] -5 < $b",
    ] {
        for argument in ["-5", "5"] {
            assert_eq!(
                input(observable, &format!("is(tier_label({argument}), 1)")),
                BoundaryInput::Unestablished,
                "{observable} / {argument}"
            );
        }
    }
    for observable in ["$b > -5", "($b) > -5", "$b < -5 ? 1 : 0"] {
        assert_eq!(
            input(observable, "is(tier_label(-5), 1)"),
            BoundaryInput::OnThreshold,
            "{observable}"
        );
    }
    assert_eq!(
        input("-5 < $b", "is(tier_label(-5), 1)"),
        BoundaryInput::OnThreshold
    );
}
