#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

fn run(args: &[&str]) -> Result<(), String> {
    let owned: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    completions(&owned)
}

fn entry(
    path: &'static str,
    class: CommandClass,
    discovery: DiscoveryPosture,
    relation: CommandRelation,
) -> CommandCatalogEntry {
    CommandCatalogEntry {
        id: "cmd:synthetic",
        path,
        aliases: &[],
        class,
        dispatch: crate::cli::command_catalog::CommandDispatch::Help,
        parser_owner: "cli::command",
        dispatch_owner: "cli::execute",
        help_owner: "cli::help",
        discovery,
        relation,
    }
}

/// Two public commands (one with two subcommands), plus an alias, an
/// advanced row and a hidden row that must never be completed.
fn synthetic() -> Vec<CommandCatalogEntry> {
    let public = |path| {
        entry(
            path,
            CommandClass::Public,
            DiscoveryPosture::OrdinaryPublic,
            CommandRelation::Canonical,
        )
    };
    vec![
        public("zeta"),
        public("alpha"),
        public("alpha two"),
        public("alpha one"),
        entry(
            "oldname",
            CommandClass::Compatibility,
            DiscoveryPosture::CompatibilityAlias,
            CommandRelation::AliasOf("alpha"),
        ),
        entry(
            "expert",
            CommandClass::Advanced,
            DiscoveryPosture::Advanced,
            CommandRelation::Canonical,
        ),
        entry(
            "internal",
            CommandClass::Internal,
            DiscoveryPosture::Hidden,
            CommandRelation::Canonical,
        ),
    ]
}

#[test]
fn tree_keeps_only_public_canonical_rows_in_sorted_order() {
    let tree = command_tree(&synthetic());
    let tops: Vec<_> = tree.keys().copied().collect();
    assert_eq!(tops, ["alpha", "zeta"]);
    let subs: Vec<_> = tree["alpha"].iter().copied().collect();
    assert_eq!(subs, ["one", "two"]);
    assert!(tree["zeta"].is_empty());
}

fn synthetic_flags(path: &str) -> Vec<FlagJson> {
    match path {
        "zeta" => vec![
            FlagJson {
                name: "--format".to_string(),
                takes_value: true,
                values: vec!["human".to_string(), "json".to_string()],
                required: false,
                repeatable: false,
                env: None,
            },
            FlagJson {
                name: "--strict".to_string(),
                takes_value: false,
                values: Vec::new(),
                required: false,
                repeatable: false,
                env: None,
            },
        ],
        "alpha one" => vec![FlagJson {
            name: "--dry-run".to_string(),
            takes_value: false,
            values: Vec::new(),
            required: false,
            repeatable: false,
            env: None,
        }],
        _ => Vec::new(),
    }
}

#[test]
fn bash_output_is_exact_for_a_synthetic_catalog() {
    let expected = "\
# bash completion for ripr. Load it with: source <(ripr completions bash)
_ripr() {
    local cur=\"${COMP_WORDS[COMP_CWORD]}\"
    local prev=\"${COMP_WORDS[COMP_CWORD-1]}\"
    if [ \"$COMP_CWORD\" -eq 1 ]; then
        if [[ \"$cur\" == -* ]]; then
            COMPREPLY=( $(compgen -W \"--help --verbose -h -v\" -- \"$cur\") )
        else
            COMPREPLY=( $(compgen -W \"alpha zeta\" -- \"$cur\") )
        fi
        return
    fi
    local cmd=\"${COMP_WORDS[1]}\"
    local sub=\"\"
    if [ \"$COMP_CWORD\" -ge 3 ] && [[ \"${COMP_WORDS[2]}\" != -* ]]; then
        case \"$cmd\" in
            alpha) sub=\"${COMP_WORDS[2]}\" ;;
        esac
    fi
    if [ \"$COMP_CWORD\" -eq 2 ] && [[ \"$cur\" != -* ]]; then
        case \"$cmd\" in
            alpha) COMPREPLY=( $(compgen -W \"one two\" -- \"$cur\") ) ; return ;;
        esac
    fi
    local path=\"$cmd\"
    if [ -n \"$sub\" ]; then
        path=\"$cmd $sub\"
    fi
    case \"$path:$prev\" in
        \"zeta:--format\") COMPREPLY=( $(compgen -W \"human json\" -- \"$cur\") ) ; return ;;
    esac
    if [[ \"$cur\" == -* ]]; then
        case \"$path\" in
            \"alpha\") COMPREPLY=( $(compgen -W \"--help --verbose -h -v\" -- \"$cur\") ) ;;
            \"alpha one\") COMPREPLY=( $(compgen -W \"--dry-run --help --verbose -h -v\" -- \"$cur\") ) ;;
            \"alpha two\") COMPREPLY=( $(compgen -W \"--help --verbose -h -v\" -- \"$cur\") ) ;;
            \"zeta\") COMPREPLY=( $(compgen -W \"--format --help --strict --verbose -h -v\" -- \"$cur\") ) ;;
        esac
    fi
}
complete -F _ripr ripr
";
    assert_eq!(
        render_with_flags("bash", &synthetic(), synthetic_flags),
        expected
    );
}

#[test]
fn zsh_output_is_exact_for_a_synthetic_catalog() {
    let expected = "\
#compdef ripr
# zsh completion for ripr. Load it with: source <(ripr completions zsh)
_ripr() {
    local cur=\"${words[CURRENT]}\"
    local prev=\"${words[CURRENT-1]}\"
    if (( CURRENT == 2 )); then
        if [[ \"$cur\" == -* ]]; then
            compadd -- --help --verbose -h -v
        else
            compadd -- alpha zeta
        fi
        return
    fi
    local cmd=\"${words[2]}\"
    local sub=\"\"
    if (( CURRENT >= 4 )) && [[ \"${words[3]}\" != -* ]]; then
        case \"$cmd\" in
            alpha) sub=\"${words[3]}\" ;;
        esac
    fi
    if (( CURRENT == 3 )) && [[ \"$cur\" != -* ]]; then
        case \"$cmd\" in
            alpha) compadd -- one two ; return ;;
        esac
    fi
    local path=\"$cmd\"
    if [[ -n \"$sub\" ]]; then
        path=\"$cmd $sub\"
    fi
    case \"$path:$prev\" in
        \"zeta:--format\") compadd -- human json ; return ;;
    esac
    if [[ \"$cur\" == -* ]]; then
        case \"$path\" in
            \"alpha\") compadd -- --help --verbose -h -v ;;
            \"alpha one\") compadd -- --dry-run --help --verbose -h -v ;;
            \"alpha two\") compadd -- --help --verbose -h -v ;;
            \"zeta\") compadd -- --format --help --strict --verbose -h -v ;;
        esac
    fi
}
if [ \"$funcstack[1]\" = \"_ripr\" ]; then
    _ripr \"$@\"
else
    compdef _ripr ripr
fi
";
    assert_eq!(
        render_with_flags("zsh", &synthetic(), synthetic_flags),
        expected
    );
}

#[test]
fn fish_output_is_exact_for_a_synthetic_catalog() {
    let expected = "\
# fish completion for ripr. Load it with: ripr completions fish | source
complete -c ripr -f -n '__fish_use_subcommand' -a 'alpha zeta'
complete -c ripr -f -n '__fish_use_subcommand' -s h -l help
complete -c ripr -f -n '__fish_use_subcommand' -s v -l verbose
complete -c ripr -f -n 'test (count (commandline -opc)) -eq 2; and contains -- alpha (commandline -opc)[2]' -a 'one two'
complete -c ripr -f -n 'test (count (commandline -opc)) -eq 2; and contains -- alpha (commandline -opc)[2]' -s h -l help
complete -c ripr -f -n 'test (count (commandline -opc)) -eq 2; and contains -- alpha (commandline -opc)[2]' -s v -l verbose
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 3; and contains -- alpha (commandline -opc)[2]; and contains -- one (commandline -opc)[3]' -s h -l help
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 3; and contains -- alpha (commandline -opc)[2]; and contains -- one (commandline -opc)[3]' -s v -l verbose
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 3; and contains -- alpha (commandline -opc)[2]; and contains -- one (commandline -opc)[3]' -l dry-run
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 3; and contains -- alpha (commandline -opc)[2]; and contains -- two (commandline -opc)[3]' -s h -l help
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 3; and contains -- alpha (commandline -opc)[2]; and contains -- two (commandline -opc)[3]' -s v -l verbose
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 2; and contains -- zeta (commandline -opc)[2]' -s h -l help
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 2; and contains -- zeta (commandline -opc)[2]' -s v -l verbose
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 2; and contains -- zeta (commandline -opc)[2]' -l format -r -a 'human json'
complete -c ripr -f -n 'test (count (commandline -opc)) -ge 2; and contains -- zeta (commandline -opc)[2]' -l strict
";
    assert_eq!(
        render_with_flags("fish", &synthetic(), synthetic_flags),
        expected
    );
}

#[test]
fn powershell_output_is_exact_for_a_synthetic_catalog() {
    let expected = "\
# PowerShell completion for ripr. Load it with: ripr completions powershell | Out-String | Invoke-Expression
Register-ArgumentCompleter -Native -CommandName ripr -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)
    $parts = @($commandAst.CommandElements | ForEach-Object { $_.ToString() })
    $done = $parts.Count - 1
    if ($wordToComplete -ne '') { $done = $done - 1 }
    $prev = if ($done -ge 1) { $parts[$done] } else { '' }
    $choices = @()
    if ($done -eq 0) {
        if ($wordToComplete -like '-*') { $choices = @('--help', '--verbose', '-h', '-v') }
        else { $choices = @('alpha', 'zeta') }
    } else {
        $cmd = $parts[1]
        $sub = ''
        if ($done -ge 2 -and $parts[2] -notlike '-*' -and $cmd -in @('alpha')) { $sub = $parts[2] }
        $path = if ($sub -ne '') { \"$cmd $sub\" } else { $cmd }
        $enumKey = \"${path}:${prev}\"
        $enums = @{
            'zeta:--format' = @('human', 'json')
        }
        $flags = @{
            'alpha' = @('--help', '--verbose', '-h', '-v')
            'alpha one' = @('--dry-run', '--help', '--verbose', '-h', '-v')
            'alpha two' = @('--help', '--verbose', '-h', '-v')
            'zeta' = @('--format', '--help', '--strict', '--verbose', '-h', '-v')
        }
        if ($enums.ContainsKey($enumKey)) {
            $choices = $enums[$enumKey]
        } elseif ($wordToComplete -like '-*') {
            if ($flags.ContainsKey($path)) { $choices = $flags[$path] }
        } elseif ($done -eq 1) {
            switch ($cmd) {
                'alpha' { $choices = @('one', 'two') }
            }
        }
    }
    $choices | Where-Object { $_ -like \"$wordToComplete*\" } | ForEach-Object {
        [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
    }
}
";
    assert_eq!(
        render_with_flags("powershell", &synthetic(), synthetic_flags),
        expected
    );
}

#[test]
fn real_catalog_scripts_include_flags_and_enum_values_from_help_flags() {
    let model = build_model(catalog(), catalog_flags_for);
    // Spot-check key commands and their typed enum sets.
    assert!(model.flags_by_path["check"].flags.contains("--format"));
    assert!(model.flags_by_path["check"].flags.contains("--mode"));
    assert!(model.flags_by_path["check"].flags.contains("--verbose"));
    assert!(model.flags_by_path["check"].flags.contains("-v"));
    assert!(model.flags_by_path["check"].flags.contains("-h"));
    assert_eq!(
        model.flags_by_path["init"].enum_values.get("--ci"),
        Some(&vec!["github".to_string(), "gitlab".to_string()])
    );
    assert_eq!(
        model.flags_by_path["check"].enum_values.get("--mode"),
        Some(&vec![
            "instant".to_string(),
            "draft".to_string(),
            "fast".to_string(),
            "deep".to_string(),
            "ready".to_string()
        ])
    );

    for shell in SHELLS {
        let script = render(shell, catalog());
        for (path, cf) in &model.flags_by_path {
            for flag in &cf.flags {
                let needle = if *shell == "fish" {
                    flag.trim_start_matches('-')
                } else {
                    flag.as_str()
                };
                assert!(
                    script.contains(needle),
                    "{shell} omits flag {flag} for {path}"
                );
            }
            for (flag, values) in &cf.enum_values {
                for value in values {
                    assert!(
                        script.contains(value),
                        "{shell} omits enum value {value} for {path} {flag}"
                    );
                }
            }
        }
    }
}

#[test]
fn no_shell_completes_an_alias_or_a_non_public_row() {
    for shell in SHELLS {
        let script = render(shell, &synthetic());
        for hidden in ["oldname", "expert", "internal"] {
            assert!(!script.contains(hidden), "{shell} completes {hidden}");
        }
    }
}

#[test]
fn real_catalog_scripts_name_real_commands_and_leave_out_aliases() {
    let tree = command_tree(catalog());
    assert!(tree.contains_key("check"));
    assert!(tree.contains_key("completions"));
    assert!(tree["cache"].contains("export"));
    for entry in catalog() {
        if entry.class == CommandClass::Compatibility {
            assert!(!tree.contains_key(entry.path), "{}", entry.path);
        }
    }
    for shell in SHELLS {
        let script = render(shell, catalog());
        assert!(script.contains("completions"), "{shell}");
    }
}

#[test]
fn arguments_are_checked() {
    assert_eq!(run(&["--help"]), Ok(()));
    assert_eq!(run(&["bash"]), Ok(()));
    let none = run(&[]).err().unwrap_or_default();
    assert!(none.contains("needs a shell name"), "{none}");
    let bad = run(&["tcsh"]).err().unwrap_or_default();
    assert!(bad.contains("tcsh") && bad.contains("bash"), "{bad}");
    let two = run(&["bash", "zsh"]).err().unwrap_or_default();
    assert!(two.contains("one shell"), "{two}");
    let flag = run(&["--bogus"]).err().unwrap_or_default();
    assert!(flag.contains("--bogus"), "{flag}");
}
