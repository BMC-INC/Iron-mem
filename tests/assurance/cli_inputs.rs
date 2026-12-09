// Included by the binary's test module so we exercise the actual derived parser.
use super::Cli;
use clap::{Command, CommandFactory, Parser};

#[test]
fn cli_input_inventory() {
    fn exercise(cmd: &Command, path: Vec<String>, counts: &mut [usize; 2]) {
        if cmd.has_subcommands() {
            for child in cmd.get_subcommands().filter(|c| c.get_name() != "help") {
                let mut next = path.clone();
                next.push(child.get_name().into());
                exercise(child, next, counts);
            }
            return;
        }
        let mut args = path.clone();
        let mut fields = Vec::new();
        for field in cmd.get_arguments() {
            if matches!(field.get_id().as_str(), "help" | "version" | "config") {
                continue;
            }
            fields.push(field.get_id().as_str());
            if let Some(long) = field.get_long() {
                let min = field.get_num_args().unwrap().min_values();
                if min > 1 {
                    args.push(format!("--{long}"));
                    args.extend((1..=min).map(|i| i.to_string()));
                    continue;
                }
                let mut flag = format!("--{long}");
                if field.get_action().takes_values() {
                    flag.push_str(if field.is_require_equals_set() {
                        "=false"
                    } else {
                        "=7"
                    });
                }
                args.push(flag);
            } else {
                args.push("7".into());
            }
        }
        let parsed = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert_eq!(parsed.config.unwrap(), std::path::Path::new("fixture.json"));
        // Prevent misspellings from silently falling through to defaults.
        args.push("--ironmem-unknown-option".into());
        assert!(Cli::try_parse_from(&args).is_err());
        counts[0] += 1;
        counts[1] += fields.len();
        println!("{}: {}", path.join(" "), fields.join(", "));
    }
    let mut root = Cli::command();
    root.build();
    let mut counts = [0, 1]; // global --config counted once
    exercise(
        &root,
        vec!["ironmem".into(), "--config=fixture.json".into()],
        &mut counts,
    );
    println!(
        "CLI parser: {} leaf commands, {} fields",
        counts[0], counts[1]
    );
    assert!(counts[0] >= 40 && counts[1] >= 100);
    for invalid in ["NaN", "1.2", "9223372036854775808"] {
        assert!(Cli::try_parse_from(["ironmem", "search", "needle", "--limit", invalid]).is_err());
    }
}
