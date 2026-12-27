//! Whether the values of a column of one type can stay when it gets another,
//! for the usable state of board `edit-schema`: PostgreSQL, the types the
//! board offers. The real page asks the db crate, for every engine.
//!
//! Not here: the draft and its statements (`draft`), the list that shows it
//! (`live`).

/// What becomes of the values.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Fit {
    /// Every value fits.
    Fits,
    /// Some may be refused or changed, and how.
    Depends(&'static str),
    /// The server won't, and what it needs.
    Cannot(&'static str),
    /// Not a type known here: the server decides.
    Unknown,
}

const USING: Fit = Fit::Cannot("needs a USING");

/// The types offered here, by the name PostgreSQL has them under too.
const KNOWN: [&str; 16] = [
    "text", "varchar", "char", "smallint", "integer", "bigint", "numeric", "double precision", "boolean", "date", "time", "timestamptz", "timestamp", "interval",
    "uuid", "jsonb",
];

/// The type's name without its numbers, and those; one still to be typed
/// ("varchar(n)") counts as 0.
fn parts(kind: &str) -> (String, Vec<i32>) {
    let low = kind.trim().to_lowercase();
    let (name, numbers) = match low.split_once('(') {
        Some((name, rest)) => {
            let (inside, after) = rest.split_once(')').unwrap_or((rest, ""));
            (format!("{}{after}", name.trim_end()), inside.split(',').map(|number| number.trim().parse().unwrap_or(0)).collect())
        }
        None => (low, Vec::new()),
    };
    let name = match name.as_str() {
        "timestamp with time zone" => "timestamptz",
        "timestamp without time zone" => "timestamp",
        "character varying" => "varchar",
        "character" => "char",
        "int" | "int4" => "integer",
        "int8" => "bigint",
        "decimal" => "numeric",
        "bool" => "boolean",
        other => other,
    };
    (name.to_string(), numbers)
}

/// How large a whole number it holds.
fn whole(name: &str) -> Option<usize> {
    ["smallint", "integer", "bigint"].iter().position(|whole| *whole == name)
}

pub(super) fn fit(from: &str, to: &str) -> Fit {
    let ((old, was), (new, now)) = (parts(from), parts(to));
    if old == new && was == now {
        return Fit::Fits;
    }
    if [&old, &new].iter().any(|name| !KNOWN.contains(&name.as_str())) {
        return Fit::Unknown;
    }
    match (old.as_str(), new.as_str()) {
        (_, "text") => Fit::Fits,
        (_, "varchar") if now.is_empty() => Fit::Fits,
        ("varchar" | "char", "varchar") if was.first() <= now.first() && !was.is_empty() => Fit::Fits,
        (_, "varchar" | "char") => Fit::Depends("longer values are refused"),
        ("numeric", "numeric") => match (was.as_slice(), now.as_slice()) {
            (_, []) => Fit::Fits,
            ([digits, after], [new_digits, new_after]) if new_after >= after && new_digits - new_after >= digits - after => Fit::Fits,
            _ => Fit::Depends("rounded; too large is refused"),
        },
        (old, new) if whole(old).is_some() && whole(new).is_some() => {
            if whole(new) > whole(old) { Fit::Fits } else { Fit::Depends("too large is refused") }
        }
        (old, "numeric") if whole(old).is_some() => if now.is_empty() { Fit::Fits } else { Fit::Depends("too large is refused") },
        ("smallint" | "integer", "double precision") => Fit::Fits,
        ("bigint" | "numeric", "double precision") => Fit::Depends("long ones lose digits"),
        ("numeric" | "double precision", new) if whole(new).is_some() || new == "numeric" => Fit::Depends("rounded; too large is refused"),
        ("date", "timestamp" | "timestamptz") => Fit::Fits,
        ("timestamp", "timestamptz") | ("timestamptz", "timestamp") => Fit::Depends("read in your session's time zone"),
        ("timestamp" | "timestamptz", "date") => Fit::Depends("the time of day goes"),
        ("timestamp" | "timestamptz" | "interval", "time") => Fit::Depends("the days go"),
        ("time", "interval") => Fit::Fits,
        _ => USING,
    }
}
