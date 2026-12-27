//! Writes the script that completes the commands and flags in a shell. The script holds the whole list, so it never starts the program and
//! never calls a service.

use crate::flags::{Flag, Kind};

pub const SHELLS: [&str; 3] = ["bash", "zsh", "fish"];

/// One command. A name of two words, such as `plan set`, is completed word by word.
pub struct Command {
    pub name: String,
    pub help: String,
    pub flags: Vec<Flag>,
    /// The values of the argument.
    pub words: Vec<&'static str>,
    /// The argument is the name of a file.
    pub file: bool,
}

/// A point of the command line: before a command, after the first word of a group, or after a whole command.
struct Place {
    name: String,
    words: Vec<(String, String)>,
    flags: Vec<Flag>,
    file: bool,
}

struct Script {
    program: String,
    function: String,
    places: Vec<Place>,
}

/// The script for a shell. The flags in `root` stand before a command.
pub fn script(shell: &str, program: &str, root: Vec<Flag>, commands: Vec<Command>) -> Result<String, String> {
    let s = Script::new(program, root, commands);
    match shell {
        "bash" => Ok(s.bash()),
        "zsh" => Ok(s.zsh()),
        "fish" => Ok(s.fish()),
        _ => Err(format!("there is no completion for {}; use one of: {}", docket_base::text::quote(shell), SHELLS.join(", "))),
    }
}

fn with_help(mut flags: Vec<Flag>) -> Vec<Flag> {
    flags.retain(|f| f.name != "help" && f.name != "h");
    flags.push(Flag::new("help", Kind::Bool, "print the help"));
    flags
}

fn dashed(f: &Flag) -> String {
    if f.name.len() == 1 {
        format!("-{}", f.name)
    } else {
        format!("--{}", f.name)
    }
}

/// The value of a flag is a file when its text begins so.
fn takes_file(f: &Flag) -> bool {
    f.has_value() && matches!(f.usage.split(' ').next(), Some("file" | "folder" | "directory"))
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn fish_quote(s: &str) -> String {
    format!("'{}'", s.replace('\\', r"\\").replace('\'', r"\'"))
}

/// An item of `_describe`: a name, a colon and its text.
fn described(name: &str, help: &str) -> String {
    let name = name.replace(':', r"\:");
    quote(&if help.is_empty() { name } else { format!("{name}:{help}") })
}

fn joined<T>(all: &[T], between: &str, text: impl Fn(&T) -> String) -> String {
    all.iter().map(text).collect::<Vec<_>>().join(between)
}

impl Place {
    /// The word before the last one, and the last one.
    fn step(&self) -> (&str, &str) {
        self.name.split_once(' ').unwrap_or(("", &self.name))
    }
}

impl Script {
    fn new(program: &str, root: Vec<Flag>, commands: Vec<Command>) -> Script {
        let mut places = vec![Place { name: String::new(), words: vec![], flags: with_help(root), file: false }];
        for c in commands {
            if let Some((first, second)) = c.name.split_once(' ') {
                let at = places.iter().position(|p| p.name == first).unwrap_or_else(|| {
                    places[0].words.push((first.into(), format!("the {first} commands")));
                    places.push(Place { name: first.into(), words: vec![], flags: with_help(vec![]), file: false });
                    places.len() - 1
                });
                places[at].words.push((second.into(), c.help.clone()));
            } else {
                places[0].words.push((c.name.clone(), c.help.clone()));
            }
            places.push(Place { name: c.name, words: c.words.iter().map(|w| (w.to_string(), String::new())).collect(), flags: with_help(c.flags), file: c.file });
        }
        places[0].words.push(("help".into(), "explain a command".into()));
        Script { program: program.into(), function: format!("_{}", program.replace('-', "_")), places }
    }

    /// Each flag with a value once.
    fn values(&self) -> Vec<&Flag> {
        let mut out: Vec<&Flag> = vec![];
        for f in self.places.iter().flat_map(|p| &p.flags) {
            if f.has_value() && !out.iter().any(|o| o.name == f.name) {
                out.push(f);
            }
        }
        out
    }

    fn value_names(&self, between: &str) -> String {
        joined(&self.values(), between, |f| dashed(f))
    }

    /// The loop that finds the place. bash and zsh differ only in the names of the words.
    fn find(&self, first: usize, words: &str, current: &str) -> String {
        let steps = joined(&self.places[1..], "|", |p| format!("'{}|{}'", p.step().0, p.step().1));
        format!(
            r#"    for ((i = {first}; i < {current}; i++)); do
        word=${{{words}[i]}}
        case $word in
            {values}) ((i++)); [[ ${{{words}[i]}} == '=' ]] && ((i++)); continue ;;
            =) ((i++)); continue ;;
            -*|help) continue ;;
        esac
        case "$place|$word" in
            {steps}) place="${{place:+$place }}$word" ;;
        esac
    done
"#,
            values = self.value_names("|")
        )
    }

    fn bash(&self) -> String {
        let (program, function) = (&self.program, &self.function);
        let mut out = format!(
            r#"# Completion of {program} for bash. For this shell:
#   eval "$({program} completion bash)"
# For every shell, put that line into ~/.bashrc.
{function}() {{
    local place="" word i list="" flags="" files="" cur=${{COMP_WORDS[COMP_CWORD]}} prev=${{COMP_WORDS[COMP_CWORD-1]}}
    COMPREPLY=()
    if [[ $cur == '=' ]]; then
        cur="" prev=${{COMP_WORDS[COMP_CWORD-1]}}
    elif [[ $prev == '=' && COMP_CWORD -gt 2 ]]; then
        prev=${{COMP_WORDS[COMP_CWORD-2]}}
    fi
"#
        );
        out += &self.find(1, "COMP_WORDS", "COMP_CWORD");
        out += "    case $prev in\n";
        for f in self.values() {
            out += &format!("        {}) {} ;;\n", dashed(f), if takes_file(f) { "files=yes" } else { "return" });
        }
        out += "        *)\n            case $place in\n";
        for p in &self.places {
            let (words, flags) = (joined(&p.words, " ", |w| w.0.clone()), joined(&p.flags, " ", dashed));
            out += &format!("                {}) list={} flags={}{} ;;\n", quote(&p.name), quote(&words), quote(&flags), if p.file { " files=yes" } else { "" });
        }
        out + &format!(
            r#"            esac
            [[ $cur == -* ]] && list=$flags files=""
            ;;
    esac
    if [[ -n $files ]]; then
        compopt -o filenames 2>/dev/null
        while IFS= read -r word; do COMPREPLY+=("$word"); done < <(compgen -f -- "$cur")
        return
    fi
    while IFS= read -r word; do COMPREPLY+=("$word"); done < <(compgen -W "$list" -- "$cur")
}}
complete -F {function} {program}
"#
        )
    }

    fn zsh(&self) -> String {
        let (program, function) = (&self.program, &self.function);
        let mut out = format!(
            r#"#compdef {program}
# Completion of {program} for zsh. For this shell, after compinit:
#   source <({program} completion zsh)
# For every shell, put that line into ~/.zshrc after compinit, or save the output as _{program} in a folder of $fpath.
{function}() {{
    local place="" word files="" prev=${{words[CURRENT-1]}}
    local -i i
    local -a list flags
"#
        );
        out += &self.find(2, "words", "CURRENT");
        out += "    case $prev in\n";
        for f in self.values() {
            out += &format!("        {}) {}; return ;;\n", dashed(f), if takes_file(f) { "_files" } else { "_message value" });
        }
        out += "    esac\n    case $place in\n";
        for p in &self.places {
            let item = |name: &str, help: &str| format!("\n                {}", described(name, help));
            out += &format!("        {})\n            list=(", quote(&p.name));
            out += &joined(&p.words, "", |w| item(&w.0, &w.1));
            out += ")\n            flags=(";
            out += &joined(&p.flags, "", |f| item(&dashed(f), &f.usage));
            out += ")\n";
            if p.file {
                out += "            files=yes\n";
            }
            out += "            ;;\n";
        }
        out + &format!(
            r#"    esac
    if [[ ${{words[CURRENT]}} == -* ]]; then
        _describe -o flag flags
        return
    fi
    (( ${{#list}} )) && _describe word list
    [[ -n $files ]] && _files
}}
if [[ ${{funcstack[1]}} == {function} || ${{funcstack[1]}} == _{program} ]]; then
    {function} "$@"
else
    compdef {function} {program}
fi
"#
        )
    }

    fn fish(&self) -> String {
        let (program, function) = (&self.program, &self.function);
        let mut out = format!(
            r#"# Completion of {program} for fish. For this shell:
#   {program} completion fish | source
# For every shell: {program} completion fish > ~/.config/fish/completions/{program}.fish
function _{function}_place
    set -l tokens (commandline -opc)
    set -e tokens[1]
    set -l place ''
    set -l skip no
    for word in $tokens
        if test $skip = yes
            set skip no
            continue
        end
        switch $word
            case {values}
                set skip yes
            case '-*' help
            case '*'
                switch "$place|$word"
"#,
            values = self.value_names(" ")
        );
        for p in &self.places[1..] {
            let (first, second) = p.step();
            out += &format!("                    case '{first}|{second}'\n                        set place '{}'\n", p.name);
        }
        out += &format!(
            r#"                end
        end
    end
    echo $place
end
function _{function}_at
    test (_{function}_place) = "$argv[1]"
end
complete -c {program} -f
"#
        );
        for p in &self.places {
            let at = format!("complete -c {program} -n \"_{function}_at '{}'\"", p.name);
            for (name, help) in &p.words {
                out += &format!("{at} -a {name} -d {}\n", fish_quote(help));
            }
            if p.file {
                out += &format!("{at} -F\n");
            }
            for f in &p.flags {
                let kind = if f.name.len() == 1 { "-s" } else { "-l" };
                let value = if takes_file(f) {
                    " -r -F"
                } else if f.has_value() {
                    " -x"
                } else {
                    ""
                };
                out += &format!("{at} {kind} {}{value} -d {}\n", f.name, fish_quote(&f.usage));
            }
        }
        out
    }
}
