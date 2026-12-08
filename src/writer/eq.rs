//! Equations in documents: written in one line as people type them, and laid out as they're
//! printed in books. `x = (-b ± sqrt(b^2 - 4ac))/(2a)` becomes a fraction with a root over
//! it; `sum_(i=1)^n i^2` a summation sign with its limits above and below; `\alpha`, `<=`,
//! `->`, `+-` the symbols they stand for.
//!
//! The rules (as Word's "linear format", and TeX's spacing): `/` makes a fraction of what's
//! either side of it (brackets round a side are dropped), `^` and `_` raise and lower the
//! next thing, `{ }` groups without brackets, round, square and curly brackets grow to fit
//! what they hold, single letters are italic, numbers and function names (sin, log, lim)
//! upright, and relations and operators get the space round them that tells them apart.
//!
//! A layout is a box (width, height above the baseline, depth below) of pieces of text and
//! lines in points, drawn on screen, into PDFs, and kept in Word files as Office Math (OMML),
//! which is read back to the typed form.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::font::Face;

// ---- what's typed ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Row(Vec<Node>),
    /// A letter (italic).
    Var(String),
    Num(String),
    /// An operator or relation, with the space it takes either side (in eighteenths of an em).
    Op(String, u8),
    /// A function's name (upright): sin, log, lim ...
    Func(String),
    /// Anything else shown as it is (punctuation, symbols).
    Sym(String),
    Frac(Box<Node>, Box<Node>),
    /// Base, below (subscript), above (superscript).
    Scripts(Box<Node>, Option<Box<Node>>, Option<Box<Node>>),
    /// A root: what's under it, and which root (none: square).
    Root(Box<Node>, Option<Box<Node>>),
    /// A big operator (∑ ∏ ∫ ...) with its limits below and above.
    Big(char, Option<Box<Node>>, Option<Box<Node>>),
    /// Brackets that grow round what they hold.
    Delim(char, char, Box<Node>),
}

/// Names after a backslash (or typed as words), and the symbols they stand for.
const NAMES: &[(&str, char)] = &[
    ("alpha", 'α'), ("beta", 'β'), ("gamma", 'γ'), ("delta", 'δ'), ("epsilon", 'ε'), ("zeta", 'ζ'), ("eta", 'η'), ("theta", 'θ'), ("iota", 'ι'),
    ("kappa", 'κ'), ("lambda", 'λ'), ("mu", 'μ'), ("nu", 'ν'), ("xi", 'ξ'), ("omicron", 'ο'), ("pi", 'π'), ("rho", 'ρ'), ("sigma", 'σ'), ("tau", 'τ'),
    ("upsilon", 'υ'), ("phi", 'φ'), ("chi", 'χ'), ("psi", 'ψ'), ("omega", 'ω'), ("Gamma", 'Γ'), ("Delta", 'Δ'), ("Theta", 'Θ'), ("Lambda", 'Λ'),
    ("Xi", 'Ξ'), ("Pi", 'Π'), ("Sigma", 'Σ'), ("Phi", 'Φ'), ("Psi", 'Ψ'), ("Omega", 'Ω'),
    ("infty", '∞'), ("infinity", '∞'), ("pm", '±'), ("mp", '∓'), ("times", '×'), ("div", '÷'), ("cdot", '·'), ("le", '≤'), ("leq", '≤'), ("ge", '≥'),
    ("geq", '≥'), ("ne", '≠'), ("neq", '≠'), ("approx", '≈'), ("equiv", '≡'), ("propto", '∝'), ("to", '→'), ("rightarrow", '→'), ("leftarrow", '←'),
    ("Rightarrow", '⇒'), ("Leftrightarrow", '⇔'), ("partial", '∂'), ("nabla", '∇'), ("in", '∈'), ("notin", '∉'), ("subset", '⊂'), ("subseteq", '⊆'),
    ("cup", '∪'), ("cap", '∩'), ("forall", '∀'), ("exists", '∃'), ("emptyset", '∅'), ("degree", '°'), ("deg", '°'), ("angle", '∠'), ("perp", '⊥'),
    ("parallel", '∥'), ("dots", '…'), ("ldots", '…'), ("cdots", '⋯'), ("prime", '′'), ("hbar", 'ℏ'), ("ell", 'ℓ'), ("Re", 'ℜ'), ("Im", 'ℑ'),
];

/// Big operators.
const BIG: &[(&str, char)] = &[("sum", '∑'), ("prod", '∏'), ("int", '∫'), ("iint", '∬'), ("oint", '∮'), ("coprod", '∐'), ("bigcup", '⋃'), ("bigcap", '⋂')];

/// Function names shown upright.
const FUNCS: &[&str] = &["sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "log", "ln", "lg", "exp", "lim", "max", "min", "sup", "inf", "det", "gcd", "mod", "arg", "dim"];

/// The space round an operator, in eighteenths of an em: relations 5, binary operators 4,
/// punctuation (after only) 3.
fn spacing(op: &str) -> u8 {
    match op {
        "=" | "<" | ">" | "≤" | "≥" | "≠" | "≈" | "≡" | "∝" | "→" | "←" | "⇒" | "⇔" | "∈" | "∉" | "⊂" | "⊆" | ":" | "∼" | "≅" => 5,
        "+" | "-" | "−" | "±" | "∓" | "×" | "÷" | "·" | "∪" | "∩" | "∘" => 4,
        _ => 0,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(String),
    Word(String),
    /// A backslash name.
    Name(String),
    Ch(char),
}

fn tokens(src: &str) -> Vec<Tok> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let s = i;
            while i < c.len() && (c[i].is_ascii_digit() || (c[i] == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit()))) {
                i += 1;
            }
            out.push(Tok::Num(c[s..i].iter().collect()));
            continue;
        }
        if ch == '\\' {
            let s = i + 1;
            i += 1;
            while i < c.len() && c[i].is_ascii_alphabetic() {
                i += 1;
            }
            out.push(Tok::Name(c[s..i].iter().collect()));
            continue;
        }
        if ch.is_alphabetic() {
            let s = i;
            while i < c.len() && c[i].is_alphabetic() {
                i += 1;
            }
            out.push(Tok::Word(c[s..i].iter().collect()));
            continue;
        }
        // Two-character shortcuts.
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        let sub = match two.as_str() {
            "<=" => Some('≤'),
            ">=" => Some('≥'),
            "!=" => Some('≠'),
            "->" => Some('→'),
            "<-" => Some('←'),
            "=>" => Some('⇒'),
            "+-" => Some('±'),
            "-+" => Some('∓'),
            "~=" => Some('≈'),
            _ => None,
        };
        if let Some(s) = sub {
            out.push(Tok::Ch(s));
            i += 2;
            continue;
        }
        out.push(Tok::Ch(match ch {
            '*' => '·',
            _ => ch,
        }));
        i += 1;
    }
    out
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

fn closer(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        _ => '|',
    }
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        t
    }
    fn at(&self, c: char) -> bool {
        self.peek() == Some(&Tok::Ch(c))
    }

    /// Things up to a closing bracket (or the end).
    fn row(&mut self, until: Option<char>) -> Node {
        let mut items: Vec<Node> = Vec::new();
        while let Some(t) = self.peek().cloned() {
            if let (Tok::Ch(c), Some(u)) = (&t, until) {
                if *c == u {
                    break;
                }
            }
            if matches!(t, Tok::Ch(')') | Tok::Ch(']') | Tok::Ch('}')) && until.is_none() {
                // A stray closing bracket: shown as it is.
                self.i += 1;
                items.push(Node::Sym(match t {
                    Tok::Ch(c) => String::from(c),
                    _ => String::new(),
                }));
                continue;
            }
            if t == Tok::Ch('/') {
                // A fraction of the thing before and the thing after.
                self.i += 1;
                let num = items.pop().map(strip).unwrap_or(Node::Row(Vec::new()));
                let den = self.piece().map(strip).unwrap_or(Node::Row(Vec::new()));
                items.push(Node::Frac(Box::new(num), Box::new(den)));
                continue;
            }
            match self.piece() {
                Some(n) => {
                    // A single unary minus before the first thing (or after an operator,
                    // or an opening bracket) takes no space.
                    let n = match n {
                        Node::Op(s, _) if (s == "−" || s == "+" || s == "±") && items.last().is_none_or(|l| matches!(l, Node::Op(..) | Node::Sym(_))) => Node::Op(s, 0),
                        n => n,
                    };
                    items.push(n);
                }
                None => break,
            }
        }
        if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Node::Row(items)
        }
    }

    /// One thing with the scripts after it.
    fn piece(&mut self) -> Option<Node> {
        let base = self.atom()?;
        let (mut sub, mut sup) = (None, None);
        loop {
            if self.at('_') && sub.is_none() {
                self.i += 1;
                sub = self.atom().map(|n| Box::new(strip(n)));
            } else if self.at('^') && sup.is_none() {
                self.i += 1;
                sup = self.atom().map(|n| Box::new(strip(n)));
            } else if self.at('\'') {
                // x' is x with a prime above.
                self.i += 1;
                let p = Node::Sym(String::from('′'));
                sup = Some(Box::new(match sup.take() {
                    Some(s) => Node::Row(Vec::from([*s, p])),
                    None => p,
                }));
            } else {
                break;
            }
        }
        Some(match base {
            Node::Big(c, None, None) => Node::Big(c, sub, sup),
            b if sub.is_none() && sup.is_none() => b,
            b => Node::Scripts(Box::new(b), sub, sup),
        })
    }

    fn group(&mut self, open: char) -> Node {
        let close = closer(open);
        let inner = self.row(Some(close));
        if self.at(close) {
            self.i += 1;
        }
        if open == '{' {
            // Braces only group (as in TeX); \{ shows them.
            return Node::Row(Vec::from([inner]));
        }
        Node::Delim(open, close, Box::new(inner))
    }

    fn atom(&mut self) -> Option<Node> {
        let t = self.next()?;
        Some(match t {
            Tok::Num(n) => Node::Num(n),
            Tok::Ch(c @ ('(' | '[' | '{')) => self.group(c),
            Tok::Ch('|') => {
                // |x|: bars that grow, when they close; a lone bar as it is.
                let save = self.i;
                let inner = self.row(Some('|'));
                if self.at('|') {
                    self.i += 1;
                    Node::Delim('|', '|', Box::new(inner))
                } else {
                    self.i = save;
                    Node::Sym(String::from('|'))
                }
            }
            Tok::Ch('√') | Tok::Ch('∛') | Tok::Ch('∜') => {
                let deg = match t {
                    Tok::Ch('∛') => Some(Box::new(Node::Num(String::from("3")))),
                    Tok::Ch('∜') => Some(Box::new(Node::Num(String::from("4")))),
                    _ => None,
                };
                let body = self.atom().map(strip).unwrap_or(Node::Row(Vec::new()));
                Node::Root(Box::new(body), deg)
            }
            Tok::Ch(c) if "∑∏∫∬∮∐⋃⋂".contains(c) => Node::Big(c, None, None),
            Tok::Ch(c) => {
                let s = String::from(match c {
                    '-' => '−',
                    c => c,
                });
                let sp = spacing(&s);
                if sp > 0 || c == '-' {
                    Node::Op(s, sp)
                } else if c == ',' || c == ';' {
                    Node::Op(s, 3)
                } else {
                    Node::Sym(s)
                }
            }
            Tok::Name(n) | Tok::Word(n) if n == "sqrt" || n == "root" || n == "cbrt" => {
                // sqrt(x), sqrt[3](x) or \sqrt[3]{x}, cbrt(x).
                let mut deg = if n == "cbrt" { Some(Box::new(Node::Num(String::from("3")))) } else { None };
                if self.at('[') {
                    self.i += 1;
                    let d = self.row(Some(']'));
                    if self.at(']') {
                        self.i += 1;
                    }
                    deg = Some(Box::new(d));
                }
                let body = self.atom().map(strip).unwrap_or(Node::Row(Vec::new()));
                Node::Root(Box::new(body), deg)
            }
            Tok::Name(n) | Tok::Word(n) if n == "frac" => {
                // \frac{a}{b}
                let a = self.atom().map(strip).unwrap_or(Node::Row(Vec::new()));
                let b = self.atom().map(strip).unwrap_or(Node::Row(Vec::new()));
                Node::Frac(Box::new(a), Box::new(b))
            }
            Tok::Name(n) | Tok::Word(n) if BIG.iter().any(|b| b.0 == n) => Node::Big(BIG.iter().find(|b| b.0 == n).unwrap().1, None, None),
            Tok::Name(n) => match NAMES.iter().find(|x| x.0 == n) {
                Some(&(_, c)) => {
                    let s = String::from(c);
                    let sp = spacing(&s);
                    if sp > 0 {
                        Node::Op(s, sp)
                    } else if c.is_alphabetic() && c.is_lowercase() {
                        Node::Var(s)
                    } else {
                        Node::Sym(s)
                    }
                }
                None if FUNCS.contains(&n.as_str()) => Node::Func(n),
                None if n == "{" || n == "}" => Node::Sym(n),
                None => Node::Sym(format!("\\{}", n)),
            },
            Tok::Word(w) => {
                if FUNCS.contains(&w.as_str()) {
                    Node::Func(w)
                } else if let Some(&(_, c)) = NAMES.iter().filter(|x| x.0.len() > 2 || x.0 == "pi").find(|x| x.0 == w) {
                    // Greek letters typed as words (alpha, pi, theta).
                    Node::Var(String::from(c))
                } else if w.chars().count() == 1 {
                    Node::Var(w)
                } else {
                    // Several letters: each its own (italic) variable, as "ac" in b²−4ac.
                    let mut v: Vec<Node> = w.chars().map(|c| Node::Var(String::from(c))).collect();
                    // (The last one takes any scripts that follow.)
                    let last = v.pop().unwrap();
                    self.i -= 1;
                    self.t[self.i] = Tok::Word(String::from(last.text()));
                    return Some(Node::Row(v)).map(|r| {
                        let next = self.piece();
                        match (r, next) {
                            (Node::Row(mut v), Some(n)) => {
                                v.push(n);
                                Node::Row(v)
                            }
                            (r, _) => r,
                        }
                    });
                }
            }
        })
    }
}

impl Node {
    fn text(&self) -> &str {
        match self {
            Node::Var(s) | Node::Num(s) | Node::Op(s, _) | Node::Func(s) | Node::Sym(s) => s,
            _ => "",
        }
    }
}

/// Brackets round a fraction's side or a script are only there to group: drop them.
fn strip(n: Node) -> Node {
    match n {
        Node::Delim('(', ')', inner) => *inner,
        Node::Row(mut v) if v.len() == 1 => strip(v.pop().unwrap()),
        n => n,
    }
}

/// The same equation with rows inside rows run together (they're drawn the same): for
/// telling whether two typed forms mean one equation.
#[allow(dead_code)] // (for the editor checks: tools/edittest)
pub fn flat(n: &Node) -> Node {
    let b = |x: &Node| Box::new(flat(x));
    let ob = |x: &Option<Box<Node>>| x.as_ref().map(|x| Box::new(flat(x)));
    match n {
        Node::Row(v) => {
            let mut out = Vec::new();
            for c in v {
                match flat(c) {
                    Node::Row(inner) => out.extend(inner),
                    c => out.push(c),
                }
            }
            if out.len() == 1 { out.pop().unwrap() } else { Node::Row(out) }
        }
        Node::Frac(a, c) => Node::Frac(b(a), b(c)),
        Node::Scripts(x, lo, hi) => Node::Scripts(b(x), ob(lo), ob(hi)),
        Node::Root(x, d) => Node::Root(b(x), ob(d)),
        Node::Big(c, lo, hi) => Node::Big(*c, ob(lo), ob(hi)),
        Node::Delim(o, c, x) => Node::Delim(*o, *c, b(x)),
        n => n.clone(),
    }
}

pub fn parse(src: &str) -> Node {
    let mut p = Parser { t: tokens(src), i: 0 };
    let mut items = Vec::new();
    while p.i < p.t.len() {
        items.push(p.row(None));
    }
    match items.len() {
        0 => Node::Row(Vec::new()),
        1 => items.pop().unwrap(),
        _ => Node::Row(items),
    }
}

// ---- laying it out ----------------------------------------------------------------------

/// A piece of a laid-out equation, in points from the box's left edge and its baseline (y
/// going down).
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Text { x: f32, y: f32, s: String, face: Face, size: f32 },
    /// A filled bar (a fraction's line, a root's top).
    Rule { x: f32, y: f32, w: f32, h: f32 },
    /// A stroke (a root's sign, a tall bracket).
    Line { pts: Vec<(f32, f32)>, w: f32 },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Boxed {
    pub w: f32,
    /// Above and below the baseline.
    pub asc: f32,
    pub desc: f32,
    pub items: Vec<Item>,
}

impl Boxed {
    fn shifted(mut self, dx: f32, dy: f32) -> Vec<Item> {
        for it in self.items.iter_mut() {
            match it {
                Item::Text { x, y, .. } | Item::Rule { x, y, .. } => {
                    *x += dx;
                    *y += dy;
                }
                Item::Line { pts, .. } => {
                    for p in pts.iter_mut() {
                        p.0 += dx;
                        p.1 += dy;
                    }
                }
            }
        }
        self.items
    }
}

fn text_w(s: &str, face: Face, size: f32) -> f32 {
    let mut f = crate::font::FONTS.lock();
    let (upem, ..) = f.vmetrics(face);
    s.chars().map(|c| f.char_units(face, c)).sum::<i32>() as f32 * size / upem as f32
}

fn text_box(s: &str, face: Face, size: f32) -> Boxed {
    let w = text_w(s, face, size);
    // Italic letters lean past their advance: a little room so the next doesn't touch.
    let w = if face.italic() { w + size * 0.04 } else { w };
    let tall = s.chars().any(|c| c.is_uppercase() || c.is_ascii_digit() || "bdfhklt()[]{}|∑∏∫√".contains(c));
    let deep = s.chars().any(|c| "gjpqyβγζημξρφχψ()[]{}|,;∫".contains(c));
    Boxed { w, asc: size * if tall { 0.74 } else { 0.52 }, desc: size * if deep { 0.22 } else { 0.02 }, items: Vec::from([Item::Text { x: 0.0, y: 0.0, s: String::from(s), face, size }]) }
}

/// The height of the maths axis (where fraction lines and minus signs sit) above the
/// baseline, for text of this size.
fn axis(size: f32) -> f32 {
    size * 0.26
}

/// Lay out an equation at `size` points (`depth`: how many fractions deep, for their size).
pub fn layout(n: &Node, size: f32, depth: u32) -> Boxed {
    let serif = |italic: bool| Face::new(true, false, italic);
    match n {
        Node::Var(s) => text_box(s, serif(s.chars().all(|c| c.is_alphabetic())), size),
        Node::Num(s) => text_box(s, serif(false), size),
        Node::Func(s) => {
            let mut b = text_box(s, serif(false), size);
            b.w += size * 3.0 / 18.0;
            b
        }
        Node::Sym(s) => text_box(s, serif(false), size),
        Node::Op(s, sp) => {
            let mut b = text_box(s, serif(false), size);
            let pad = size * *sp as f32 / 18.0;
            // Punctuation takes its space after it only.
            let (before, after) = if s == "," || s == ";" { (0.0, pad) } else { (pad, pad) };
            let items = b.clone().shifted(before, 0.0);
            b.items = items;
            b.w += before + after;
            b.asc = b.asc.max(size * 0.55);
            b
        }
        Node::Row(v) => {
            let mut out = Boxed::default();
            for (k, c) in v.iter().enumerate() {
                let b = layout(c, size, depth);
                // A big operator or a function name and what follows: a thin space.
                let gap = if k > 0 && matches!(v[k - 1], Node::Big(..)) { size * 2.0 / 18.0 } else { 0.0 };
                out.asc = out.asc.max(b.asc);
                out.desc = out.desc.max(b.desc);
                let x = out.w + gap;
                out.w = x + b.w;
                out.items.extend(b.shifted(x, 0.0));
            }
            out
        }
        Node::Frac(a, b) => {
            // Each level of fraction a little smaller, down to about half size.
            let k = if depth == 0 { 0.9 } else { 0.8 };
            let inner = (size * k).max(size.min(6.0));
            let (na, nb) = (layout(a, inner, depth + 1), layout(b, inner, depth + 1));
            let t = (size * 0.06).max(0.5);
            let gap = size * 0.14;
            let w = na.w.max(nb.w) + size * 0.3;
            let ax = axis(size);
            let num_base = -(ax + t / 2.0 + gap + na.desc);
            let den_base = -ax + t / 2.0 + gap + nb.asc;
            let mut items = Vec::new();
            items.extend(na.clone().shifted((w - na.w) / 2.0, num_base));
            items.extend(nb.clone().shifted((w - nb.w) / 2.0, den_base));
            items.push(Item::Rule { x: size * 0.08, y: -ax - t / 2.0, w: w - size * 0.16, h: t });
            Boxed { w, asc: -num_base + na.asc, desc: den_base + nb.desc, items }
        }
        Node::Scripts(base, sub, sup) if matches!(&**base, Node::Func(f) if matches!(f.as_str(), "lim" | "max" | "min" | "sup" | "inf")) => {
            // lim, max and min take their limits under (and over) the word.
            let b = layout(base, size, depth);
            let small = (size * 0.7).max(5.0);
            let (lb, hb) = (sub.as_ref().map(|n| layout(n, small, depth)), sup.as_ref().map(|n| layout(n, small, depth)));
            let w = b.w.max(lb.as_ref().map_or(0.0, |x| x.w)).max(hb.as_ref().map_or(0.0, |x| x.w));
            let mut items = b.clone().shifted((w - b.w) / 2.0, 0.0);
            let (mut asc, mut desc) = (b.asc, b.desc);
            if let Some(l) = lb {
                let y = b.desc + size * 0.1 + l.asc;
                items.extend(l.clone().shifted((w - l.w) / 2.0, y));
                desc = y + l.desc;
            }
            if let Some(h) = hb {
                let y = -(b.asc + size * 0.1 + h.desc);
                items.extend(h.clone().shifted((w - h.w) / 2.0, y));
                asc = -y + h.asc;
            }
            Boxed { w: w + size * 3.0 / 18.0, asc, desc, items }
        }
        Node::Scripts(base, sub, sup) => {
            let b = layout(base, size, depth);
            let small = (size * 0.7).max(5.0);
            let (sb, sp) = (sub.as_ref().map(|s| layout(s, small, depth)), sup.as_ref().map(|s| layout(s, small, depth)));
            let mut items = b.clone().shifted(0.0, 0.0);
            let x = b.w + size * 0.02;
            let mut asc = b.asc;
            let mut desc = b.desc;
            // Raised to above the middle of the base, lowered to below its baseline; apart from
            // each other when both are there.
            let mut up = (b.asc - small * 0.45).max(size * 0.38);
            let mut down = (b.desc + small * 0.1).max(size * 0.18);
            if let (Some(p), Some(q)) = (&sp, &sb) {
                let clear = (up - p.desc) - (q.asc - down);
                if clear < size * 0.1 {
                    let more = (size * 0.1 - clear) / 2.0;
                    up += more;
                    down += more;
                }
            }
            let mut w = b.w;
            if let Some(p) = sp {
                asc = asc.max(up + p.asc);
                w = w.max(x + p.w);
                items.extend(p.clone().shifted(x, -up));
            }
            if let Some(q) = sb {
                desc = desc.max(down + q.desc);
                w = w.max(x + q.w);
                items.extend(q.clone().shifted(x, down));
            }
            Boxed { w: w + size * 0.04, asc, desc, items }
        }
        Node::Root(body, deg) => {
            let b = layout(body, size, depth);
            let t = (size * 0.06).max(0.5);
            let clear = size * 0.12;
            let top = b.asc + clear + t;
            let bottom = b.desc.max(size * 0.05);
            let sign_w = size * 0.55;
            // A degree (³√) sits in the crook of the sign.
            let (dw, dbox) = match deg {
                Some(d) => {
                    let db = layout(d, (size * 0.55).max(5.0), depth);
                    ((db.w - sign_w * 0.45).max(0.0), Some(db))
                }
                None => (0.0, None),
            };
            let x0 = dw;
            let mut items = Vec::new();
            // The sign: a short rise, a stroke down to below the baseline, a long stroke up to
            // the top, then the bar over what's under it.
            let mid = -(top - bottom) * 0.42 + bottom * 0.4;
            items.push(Item::Line { pts: Vec::from([(x0, mid + size * 0.06), (x0 + sign_w * 0.22, mid - size * 0.02), (x0 + sign_w * 0.5, bottom), (x0 + sign_w, -top + t / 2.0)]), w: t });
            items.push(Item::Rule { x: x0 + sign_w, y: -top, w: b.w + size * 0.12, h: t });
            if let Some(db) = dbox {
                items.extend(db.clone().shifted(0.0, mid - size * 0.12));
            }
            items.extend(b.clone().shifted(x0 + sign_w + size * 0.06, 0.0));
            Boxed { w: x0 + sign_w + b.w + size * 0.18, asc: top + size * 0.04, desc: bottom, items }
        }
        Node::Big(c, lo, hi) => {
            let integral = "∫∬∮".contains(*c);
            let big = size * if integral { 1.8 } else { 1.9 };
            let face = Face::Serif;
            let g = text_box(&String::from(*c), face, big);
            // The sign centred on the axis.
            let ax = axis(size);
            let gh = big * if integral { 0.95 } else { 0.78 };
            let base = ax + gh / 2.0 - g.desc.min(gh * 0.2);
            let gw = text_w(&String::from(*c), face, big);
            let small = (size * 0.7).max(5.0);
            let (lb, hb) = (lo.as_ref().map(|n| layout(n, small, depth)), hi.as_ref().map(|n| layout(n, small, depth)));
            let mut items = Vec::new();
            let sign_top = base - gh;
            if integral {
                // Limits beside the sign, low and high.
                items.extend(g.clone().shifted(0.0, base - g.desc));
                let x = gw * 0.85;
                let mut w = gw;
                let mut asc = -sign_top;
                let mut desc = base;
                if let Some(h) = hb {
                    items.extend(h.clone().shifted(x + size * 0.15, sign_top + h.asc));
                    w = w.max(x + size * 0.15 + h.w);
                    asc = asc.max(-sign_top);
                }
                if let Some(l) = lb {
                    items.extend(l.clone().shifted(x - size * 0.05, base - size * 0.05));
                    w = w.max(x - size * 0.05 + l.w);
                    desc = desc.max(base - size * 0.05 + l.desc);
                }
                Boxed { w: w + size * 0.1, asc, desc, items }
            } else {
                // Limits above and below, everything centred.
                let w = gw.max(lb.as_ref().map_or(0.0, |b| b.w)).max(hb.as_ref().map_or(0.0, |b| b.w));
                items.extend(g.clone().shifted((w - gw) / 2.0, base - g.desc));
                let mut asc = -sign_top;
                let mut desc = base;
                if let Some(h) = hb {
                    let y = sign_top - size * 0.12 - h.desc;
                    items.extend(h.clone().shifted((w - h.w) / 2.0, y));
                    asc = -(y - h.asc);
                }
                if let Some(l) = lb {
                    let y = base + size * 0.12 + l.asc;
                    items.extend(l.clone().shifted((w - l.w) / 2.0, y));
                    desc = y + l.desc;
                }
                Boxed { w, asc, desc, items }
            }
        }
        Node::Delim(open, close, inner) => {
            let b = layout(inner, size, depth);
            let ax = axis(size);
            // Tall enough for what's inside, centred on the axis.
            let half = (b.asc - ax).max(b.desc + ax).max(size * 0.5) + size * 0.08;
            let (top, bottom) = (-(ax + half), -(ax - half));
            let tall = half * 2.0 > size * 1.25;
            let bw = if tall { size * 0.38 } else { text_w(&String::from(*open), Face::Serif, size) };
            let mut items = Vec::new();
            let put = |items: &mut Vec<Item>, ch: char, x: f32, left: bool| {
                if !tall {
                    items.push(Item::Text { x, y: 0.0, s: String::from(ch), face: Face::Serif, size });
                    return;
                }
                let t = (size * 0.06).max(0.6);
                let (x0, x1) = if left { (x + bw * 0.8, x + bw * 0.25) } else { (x + bw * 0.2, x + bw * 0.75) };
                let pts: Vec<(f32, f32)> = match ch {
                    '(' | ')' => (0..=16).map(|k| {
                        // A flattened arc from top to bottom.
                        let a = k as f32 / 16.0;
                        let bulge = libm::sinf(a * core::f32::consts::PI);
                        (x0 + (x1 - x0) * bulge, top + (bottom - top) * a)
                    }).collect(),
                    '[' | ']' => Vec::from([(x0, top), (x1, top), (x1, bottom), (x0, bottom)]),
                    '|' => Vec::from([(x + bw / 2.0, top), (x + bw / 2.0, bottom)]),
                    _ => {
                        // { and }: two arcs meeting at a point in the middle.
                        let m = (top + bottom) / 2.0;
                        let tip = if left { x + bw * 0.1 } else { x + bw * 0.9 };
                        let stem = if left { x + bw * 0.5 } else { x + bw * 0.5 };
                        let end = if left { x + bw * 0.9 } else { x + bw * 0.1 };
                        Vec::from([(end, top), (stem, top + (m - top) * 0.15), (stem, m - (m - top) * 0.2), (tip, m), (stem, m + (bottom - m) * 0.2), (stem, bottom - (bottom - m) * 0.15), (end, bottom)])
                    }
                };
                items.push(Item::Line { pts, w: t });
            };
            put(&mut items, *open, 0.0, true);
            items.extend(b.clone().shifted(bw + size * 0.04, 0.0));
            let cx = bw + size * 0.08 + b.w;
            put(&mut items, *close, cx, false);
            let (asc, desc) = if tall { (-top, bottom) } else { (b.asc.max(size * 0.74), b.desc.max(size * 0.22)) };
            Boxed { w: cx + bw, asc, desc, items }
        }
    }
}

/// An equation from what's typed, laid out at `size` points, with a little room each side.
pub fn typeset(src: &str, size: f32) -> Boxed {
    let n = parse(src);
    let mut b = layout(&n, size, 0);
    let pad = size * 0.1;
    b.items = b.clone().shifted(pad, 0.0);
    b.w += 2.0 * pad;
    b.asc += size * 0.08;
    b.desc += size * 0.08;
    b
}

// ---- drawing --------------------------------------------------------------------------

/// Draw a laid-out equation with its left edge at `x` and baseline at `base` (pixels), at
/// `k` pixels a point.
pub fn draw(c: &mut crate::gfx::Canvas, b: &Boxed, x: f32, base: f32, k: f32, color: u32) {
    for it in &b.items {
        match it {
            Item::Text { x: tx, y, s, face, size } => {
                let px = (size * k + 0.5) as u16;
                if px > 0 {
                    c.text_face(((x + tx * k) * 64.0) as i32, (base + y * k + 0.5) as i32, s, *face, px, color);
                }
            }
            Item::Rule { x: rx, y, w, h } => {
                let (x0, y0) = ((x + rx * k + 0.5) as i32, (base + y * k + 0.5) as i32);
                c.fill_rect(x0, y0, ((w * k) as i32).max(1), ((h * k + 0.5) as i32).max(1), color);
            }
            Item::Line { pts, w } => {
                let p: Vec<(i32, i32)> = pts.iter().map(|&(px, py)| ((x + px * k + 0.5) as i32, (base + py * k + 0.5) as i32)).collect();
                c.stroke_alpha(&p, ((w * k / 2.0 + 0.5) as i32).max(1), color, 255);
            }
        }
    }
}

/// The same into a PDF page (points from the page's top-left).
pub fn draw_pdf(pdf: &mut crate::pdf::write::DocPdf, b: &Boxed, x: f32, base: f32, color: u32) {
    for it in &b.items {
        match it {
            Item::Text { x: tx, y, s, face, size } => pdf.text(x + tx, base + y, s, *face, *size, color),
            Item::Rule { x: rx, y, w, h } => pdf.rect(x + rx, base + y, *w, *h, color),
            Item::Line { pts, w } => {
                let p: Vec<(f32, f32)> = pts.iter().map(|&(px, py)| (x + px, base + py)).collect();
                pdf.polyline(&p, *w, color);
            }
        }
    }
}

// ---- Office Math (OMML) in Word files ---------------------------------------------------

fn esc(s: &str) -> String {
    crate::doc::xml::escape(s)
}

fn run(s: &str, plain: bool) -> String {
    // Upright text says so; letters are italic by default in Office Math.
    let pr = if plain { "<m:rPr><m:sty m:val=\"p\"/></m:rPr>" } else { "" };
    format!("<m:r>{}<w:rPr><w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/></w:rPr><m:t xml:space=\"preserve\">{}</m:t></m:r>", pr, esc(s))
}

fn omml_of(n: &Node) -> String {
    let e = |n: &Node| format!("<m:e>{}</m:e>", omml_of(n));
    match n {
        Node::Row(v) => v.iter().map(omml_of).collect(),
        Node::Var(s) => run(s, false),
        Node::Num(s) | Node::Sym(s) | Node::Op(s, _) => run(s, true),
        Node::Func(s) => format!("<m:func><m:fName>{}</m:fName><m:e/></m:func>", run(s, true)),
        Node::Frac(a, b) => format!("<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>", omml_of(a), omml_of(b)),
        Node::Scripts(b, sub, sup) => match (sub, sup) {
            (Some(lo), Some(hi)) => format!("<m:sSubSup>{}<m:sub>{}</m:sub><m:sup>{}</m:sup></m:sSubSup>", e(b), omml_of(lo), omml_of(hi)),
            (Some(lo), None) => format!("<m:sSub>{}<m:sub>{}</m:sub></m:sSub>", e(b), omml_of(lo)),
            (None, Some(hi)) => format!("<m:sSup>{}<m:sup>{}</m:sup></m:sSup>", e(b), omml_of(hi)),
            (None, None) => omml_of(b),
        },
        Node::Root(b, deg) => match deg {
            Some(d) => format!("<m:rad><m:deg>{}</m:deg>{}</m:rad>", omml_of(d), e(b)),
            None => format!("<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/>{}</m:rad>", e(b)),
        },
        Node::Big(c, lo, hi) => {
            let mut pr = format!("<m:naryPr><m:chr m:val=\"{}\"/><m:limLoc m:val=\"{}\"/>", c, if "∫∬∮".contains(*c) { "subSup" } else { "undOvr" });
            if lo.is_none() {
                pr += "<m:subHide m:val=\"1\"/>";
            }
            if hi.is_none() {
                pr += "<m:supHide m:val=\"1\"/>";
            }
            pr += "</m:naryPr>";
            format!("<m:nary>{}<m:sub>{}</m:sub><m:sup>{}</m:sup><m:e/></m:nary>", pr, lo.as_ref().map_or(String::new(), |n| omml_of(n)), hi.as_ref().map_or(String::new(), |n| omml_of(n)))
        }
        Node::Delim(o, c, inner) => format!("<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr>{}</m:d>", esc(&String::from(*o)), esc(&String::from(*c)), e(inner)),
    }
}

/// An equation as Office Math, for a Word file.
pub fn to_omml(src: &str) -> String {
    format!("<m:oMath>{}</m:oMath>", omml_of(&parse(src)))
}

/// Office Math (the XML inside m:oMath) back to the typed form. Unknown pieces keep their
/// text.
pub fn from_omml(xml: &str) -> String {
    use crate::doc::xml::{attr, local, Ev, Reader};
    // Build a small tree of the elements, then write it out.
    #[derive(Default)]
    struct El {
        name: String,
        attrs: Vec<(String, String)>,
        kids: Vec<El>,
        text: String,
    }
    let mut stack: Vec<El> = Vec::from([El::default()]);
    let mut r = Reader::new(xml.as_bytes());
    while let Some(ev) = r.next() {
        match ev {
            Ev::Start { name, attrs, empty } => {
                let el = El { name: String::from(local(name)), attrs: attrs.iter().map(|(k, v)| (String::from(local(k)), v.clone())).collect(), ..Default::default() };
                let _ = attr;
                if empty {
                    stack.last_mut().unwrap().kids.push(el);
                } else {
                    stack.push(el);
                }
            }
            Ev::End(_) => {
                if stack.len() > 1 {
                    let el = stack.pop().unwrap();
                    stack.last_mut().unwrap().kids.push(el);
                }
            }
            Ev::Text(t) => {
                if stack.last().is_some_and(|e| e.name == "t") {
                    stack.last_mut().unwrap().text.push_str(&t);
                }
            }
        }
    }
    fn kid<'a>(e: &'a El, n: &str) -> Option<&'a El> {
        e.kids.iter().find(|k| k.name == n)
    }
    fn val(e: &El, n: &str) -> Option<String> {
        kid(e, n).and_then(|k| k.attrs.iter().find(|a| a.0 == "val").map(|a| a.1.clone()))
    }
    fn group(s: String) -> String {
        // One letter or one number needs no brackets; more do.
        let s = String::from(s.trim());
        let simple = s.chars().count() <= 1 || s.chars().all(|c| c.is_ascii_digit() || c == '.') || FUNCS.contains(&s.as_str());
        if simple { s } else { format!("({})", s) }
    }
    /// Pieces put together, with a space where two words would otherwise run into one.
    fn join(parts: impl Iterator<Item = String>) -> String {
        let mut acc = String::new();
        for p in parts {
            if p.is_empty() {
                continue;
            }
            let joins = acc.chars().last().is_some_and(|a| a.is_alphanumeric()) && p.chars().next().is_some_and(|b| b.is_alphanumeric());
            if joins {
                acc.push(' ');
            }
            acc.push_str(&p);
        }
        acc
    }
    fn out(e: &El) -> String {
        let inner = |n: &str| kid(e, n).map(out).unwrap_or_default();
        match e.name.as_str() {
            "t" => e.text.clone(),
            "f" => format!("{}/{}", group(inner("num")), group(inner("den"))),
            "sSup" => format!("{}^{}", group(inner("e")), group(inner("sup"))),
            "sSub" => format!("{}_{}", group(inner("e")), group(inner("sub"))),
            "sSubSup" => format!("{}_{}^{}", group(inner("e")), group(inner("sub")), group(inner("sup"))),
            "rad" => {
                let deg = inner("deg");
                if deg.is_empty() { format!("sqrt({})", inner("e")) } else { format!("sqrt[{}]({})", deg, inner("e")) }
            }
            "nary" => {
                let pr = kid(e, "naryPr");
                let chr = pr.and_then(|p| val(p, "chr")).unwrap_or_else(|| String::from("∫"));
                let mut s = chr;
                let (lo, hi) = (inner("sub"), inner("sup"));
                if !lo.is_empty() {
                    s += &format!("_{}", group(lo));
                }
                if !hi.is_empty() {
                    s += &format!("^{}", group(hi));
                }
                let body = inner("e");
                if body.is_empty() { s } else { format!("{} {}", s, body) }
            }
            "d" => {
                let pr = kid(e, "dPr");
                let o = pr.and_then(|p| val(p, "begChr")).unwrap_or_else(|| String::from("("));
                let c = pr.and_then(|p| val(p, "endChr")).unwrap_or_else(|| String::from(")"));
                let parts: Vec<String> = e.kids.iter().filter(|k| k.name == "e").map(out).collect();
                format!("{}{}{}", o, parts.join(","), c)
            }
            "func" => {
                let body = inner("e");
                format!("{}{}", inner("fName"), if body.is_empty() { String::new() } else { format!(" {}", body) })
            }
            "limLow" => format!("{}_{}", inner("e"), group(inner("lim"))),
            "limUpp" => format!("{}^{}", inner("e"), group(inner("lim"))),
            "rPr" | "ctrlPr" | "fPr" | "sSupPr" | "sSubPr" | "radPr" | "naryPr" | "dPr" | "funcPr" | "oMathParaPr" => String::new(),
            _ => join(e.kids.iter().map(out)),
        }
    }
    let s = out(&stack[0]);
    // Office Math writes the minus as − and multiplication as ·: as typed.
    s.replace('−', "-").trim().into()
}
