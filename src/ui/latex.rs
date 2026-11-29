//! A small LaTeX math to Unicode converter: symbols, Greek letters, super- and subscripts,
//! fractions and roots. Commands it doesn't know stay as written.

/// The Unicode reading of the LaTeX math `source`.
pub fn to_unicode(source: &str) -> String {
    let mut parser = Parser {
        chars: source.chars().collect(),
        pos: 0,
    };
    parser.sequence(false).trim().to_string()
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    /// Everything up to the end, or up to the closing `}` of a group.
    fn sequence(&mut self, in_group: bool) -> String {
        let mut out = String::new();
        while let Some(c) = self.bump() {
            match c {
                '}' if in_group => break,
                '{' => out.push_str(&self.sequence(true)),
                '\\' => out.push_str(&self.command()),
                '^' => out.push_str(&script(&self.argument(), true)),
                '_' => out.push_str(&script(&self.argument(), false)),
                '\'' => out.push('′'),
                '~' | '&' => push_space(&mut out),
                c if c.is_whitespace() => push_space(&mut out),
                c => out.push(c),
            }
        }
        out
    }

    /// One argument: a group, a command or a single character.
    fn argument(&mut self) -> String {
        self.skip_spaces();
        match self.bump() {
            Some('{') => self.sequence(true),
            Some('\\') => self.command(),
            Some(c) => c.to_string(),
            None => String::new(),
        }
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn command(&mut self) -> String {
        let Some(first) = self.bump() else {
            return "\\".into();
        };
        if !first.is_ascii_alphabetic() {
            return escaped(first).to_string();
        }
        let mut name = first.to_string();
        while let Some(c) = self.peek().filter(char::is_ascii_alphabetic) {
            name.push(c);
            self.pos += 1;
        }
        self.named(&name)
    }

    fn named(&mut self, name: &str) -> String {
        match name {
            "frac" | "dfrac" | "tfrac" => {
                let (top, bottom) = (self.argument(), self.argument());
                format!("{}/{}", wrap(&top), wrap(&bottom))
            }
            "sqrt" => self.root(),
            "pmod" => format!("(mod {})", self.argument().trim()),
            "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl"
            | "Bigr" => {
                if self.peek() == Some('.') {
                    self.pos += 1;
                }
                String::new()
            }
            "mathbb" => self.argument().chars().map(double_struck).collect(),
            "vec" => accent(&self.argument(), '\u{20D7}'),
            "hat" | "widehat" => accent(&self.argument(), '\u{0302}'),
            "bar" | "overline" => accent(&self.argument(), '\u{0305}'),
            "tilde" | "widetilde" => accent(&self.argument(), '\u{0303}'),
            "dot" => accent(&self.argument(), '\u{0307}'),
            _ if is_text(name) => self.argument(),
            _ => symbol(name)
                .map(str::to_string)
                .unwrap_or_else(|| format!("\\{name}")),
        }
    }

    /// `\sqrt{x}` or `\sqrt[n]{x}`.
    fn root(&mut self) -> String {
        let mut degree = String::new();
        if self.peek() == Some('[') {
            self.pos += 1;
            while let Some(c) = self.bump().filter(|&c| c != ']') {
                degree.push(c);
            }
        }
        let radicand = wrap(&self.argument());
        match degree.as_str() {
            "" => format!("√{radicand}"),
            "3" => format!("∛{radicand}"),
            "4" => format!("∜{radicand}"),
            _ => format!("{}√{radicand}", script(&degree, true)),
        }
    }
}

fn push_space(out: &mut String) {
    if !out.is_empty() && !out.ends_with(' ') {
        out.push(' ');
    }
}

/// Parentheses around a fraction part or root that is more than one number or name.
fn wrap(text: &str) -> String {
    let text = text.trim();
    let simple = text.chars().all(|c| c.is_alphanumeric() || c == '.');
    if simple || text.is_empty() {
        text.to_string()
    } else {
        format!("({text})")
    }
}

/// Super- or subscript characters when every character has one, else `^(..)` / `_(..)`.
fn script(text: &str, up: bool) -> String {
    let text = text.trim();
    let mapped: Option<String> = text
        .chars()
        .map(|c| if up { superscript(c) } else { subscript(c) })
        .collect();
    match mapped {
        Some(mapped) if !mapped.is_empty() => mapped,
        _ => {
            let mark = if up { '^' } else { '_' };
            match text.chars().count() {
                1 => format!("{mark}{text}"),
                _ => format!("{mark}({text})"),
            }
        }
    }
}

fn accent(text: &str, mark: char) -> String {
    match text.chars().count() {
        1 => format!("{text}{mark}"),
        _ => text.to_string(),
    }
}

/// Commands whose argument is shown as plain text.
fn is_text(name: &str) -> bool {
    matches!(
        name,
        "text"
            | "textrm"
            | "textbf"
            | "textit"
            | "mathrm"
            | "mathbf"
            | "mathit"
            | "mathsf"
            | "mathtt"
            | "mathcal"
            | "boldsymbol"
            | "operatorname"
            | "mbox"
    )
}

/// What a backslash before a non-letter stands for.
fn escaped(c: char) -> &'static str {
    match c {
        ',' | ':' | ';' | ' ' | '\\' => " ",
        '!' => "",
        '{' => "{",
        '}' => "}",
        '%' => "%",
        '$' => "$",
        '_' => "_",
        '&' => "&",
        '#' => "#",
        '|' => "‖",
        _ => "\\",
    }
}

fn symbol(name: &str) -> Option<&'static str> {
    greek(name)
        .or_else(|| relation(name))
        .or_else(|| operator(name))
        .or_else(|| function(name))
}

fn greek(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        _ => return None,
    })
}

fn relation(name: &str) -> Option<&'static str> {
    Some(match name {
        "sim" => "∼",
        "approx" => "≈",
        "simeq" => "≃",
        "cong" => "≅",
        "equiv" => "≡",
        "propto" => "∝",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ll" => "≪",
        "gg" => "≫",
        "ne" | "neq" => "≠",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "to" | "rightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "perp" => "⊥",
        "parallel" => "∥",
        "mid" => "|",
        _ => return None,
    })
}

fn operator(name: &str) -> Option<&'static str> {
    Some(match name {
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "ast" => "∗",
        "circ" => "∘",
        "bullet" => "•",
        "cup" => "∪",
        "cap" => "∩",
        "setminus" => "∖",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "neg" | "lnot" => "¬",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "oint" => "∮",
        "partial" => "∂",
        "nabla" => "∇",
        "infty" => "∞",
        "forall" => "∀",
        "exists" => "∃",
        "emptyset" | "varnothing" => "∅",
        "ldots" | "dots" | "cdots" => "…",
        "angle" => "∠",
        "degree" => "°",
        "prime" => "′",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "quad" | "qquad" => " ",
        _ => return None,
    })
}

/// Function names written upright in LaTeX, shown as their name.
fn function(name: &str) -> Option<&'static str> {
    Some(match name {
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "log" => "log",
        "ln" => "ln",
        "exp" => "exp",
        "lim" => "lim",
        "max" => "max",
        "min" => "min",
        "det" => "det",
        "gcd" => "gcd",
        "mod" | "bmod" => "mod",
        _ => return None,
    })
}

/// Blackboard bold; the letters Unicode placed in Letterlike Symbols first, then the block
/// of mathematical double-struck letters and digits.
fn double_struck(c: char) -> char {
    let base = match c {
        'C' => return 'ℂ',
        'H' => return 'ℍ',
        'N' => return 'ℕ',
        'P' => return 'ℙ',
        'Q' => return 'ℚ',
        'R' => return 'ℝ',
        'Z' => return 'ℤ',
        'A'..='Z' => 0x1D538 + (c as u32 - 'A' as u32),
        'a'..='z' => 0x1D552 + (c as u32 - 'a' as u32),
        '0'..='9' => 0x1D7D8 + (c as u32 - '0' as u32),
        _ => return c,
    };
    char::from_u32(base).unwrap_or(c)
}

fn superscript(c: char) -> Option<char> {
    const FROM: &str = "0123456789+-=()niaTbcdefghjklmoprstuvwxyz′*";
    const TO: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿⁱᵃᵀᵇᶜᵈᵉᶠᵍʰʲᵏˡᵐᵒᵖʳˢᵗᵘᵛʷˣʸᶻ′*";
    lookup(c, FROM, TO)
}

fn subscript(c: char) -> Option<char> {
    const FROM: &str = "0123456789+-=()aehijklmnoprstuvx";
    const TO: &str = "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓ";
    lookup(c, FROM, TO)
}

fn lookup(c: char, from: &str, to: &str) -> Option<char> {
    let index = from.chars().position(|f| f == c)?;
    to.chars().nth(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_and_scripts_become_unicode() {
        assert_eq!(to_unicode(r"\sim 2\times10^{8}"), "∼ 2×10⁸");
        assert_eq!(to_unicode(r"x_1^2 + \alpha_{n}"), "x₁² + αₙ");
        assert_eq!(to_unicode(r"a \le b \neq c"), "a ≤ b ≠ c");
    }

    #[test]
    fn fractions_and_roots_get_parentheses_when_needed() {
        assert_eq!(to_unicode(r"\frac{1}{2}"), "1/2");
        assert_eq!(to_unicode(r"\frac{a+b}{2c}"), "(a+b)/2c");
        assert_eq!(to_unicode(r"\sqrt{x}"), "√x");
        assert_eq!(to_unicode(r"\sqrt[3]{x+1}"), "∛(x+1)");
    }

    #[test]
    fn scripts_without_unicode_forms_stay_readable() {
        assert_eq!(to_unicode(r"e^{\pi i}"), "e^(π i)");
        assert_eq!(to_unicode(r"x_{\beta}"), "x_β");
    }

    #[test]
    fn text_sets_and_delimiters() {
        assert_eq!(to_unicode(r"\text{if } x \in \mathbb{R}"), "if x ∈ ℝ");
        assert_eq!(to_unicode(r"\left( x \right)"), "( x )");
        assert_eq!(to_unicode(r"\{1, 2\}"), "{1, 2}");
    }

    #[test]
    fn modular_congruence_and_number_sets() {
        assert_eq!(to_unicode(r"p \equiv 1 \pmod 3"), "p ≡ 1 (mod 3)");
        assert_eq!(to_unicode(r"p \equiv 1 \pmod{n+1}"), "p ≡ 1 (mod n+1)");
        assert_eq!(to_unicode(r"\#E(\mathbb{F}_p)"), "#E(𝔽ₚ)");
    }

    #[test]
    fn unknown_commands_stay_as_written() {
        assert_eq!(to_unicode(r"\foo x"), r"\foo x");
    }
}
