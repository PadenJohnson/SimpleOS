//! What each spreadsheet function is for and what it takes, shown while a formula is typed
//! (the names that start with what's been typed, and the arguments of the function the
//! cursor is in) and in the list of every function by kind. Every function the formula
//! engine knows has a line here, and every line is one it knows (checked by doctest).

/// Kinds of function, as the list groups them.
pub const KINDS: [&str; 10] = ["Sums and maths", "Statistics", "Logic", "Text", "Dates and times", "Looking things up", "Money", "Chances (probability)", "Matrices and fits", "About cells"];

/// NAME|arguments|what it does|kind (an index into KINDS). Arguments in [ ] may be left out.
const TABLE: &str = "\
ABS|number|The number without its sign|0
ACOS|number|The angle (in radians) whose cosine is the number|0
ACOSH|number|Inverse hyperbolic cosine|0
ADDRESS|row, column, [absolute], [a1], [sheet]|A cell's address as text, such as $C$2|5
AND|test1, [test2], ...|TRUE if every test is TRUE|2
ARABIC|roman|The number a Roman numeral stands for|3
ASIN|number|The angle (in radians) whose sine is the number|0
ASINH|number|Inverse hyperbolic sine|0
ATAN|number|The angle (in radians) whose tangent is the number|0
ATAN2|x, y|The angle (in radians) from the x axis to the point (x, y)|0
ATANH|number|Inverse hyperbolic tangent|0
AVEDEV|number1, [number2], ...|Average distance of the numbers from their average|1
AVERAGE|number1, [number2], ...|The average (mean) of the numbers|1
AVERAGEA|value1, [value2], ...|Average counting words as 0 and TRUE as 1|1
AVERAGEIF|range, test, [average_range]|Average of the cells that pass a test such as \">10\"|1
AVERAGEIFS|average_range, range1, test1, ...|Average of the cells whose rows pass every test|1
BASE|number, base, [min_digits]|A number written in another base (2 to 36)|0
BIN2DEC|binary|A binary number as an ordinary one|0
BINOM.DIST|successes, trials, chance, cumulative|Chance of so many successes in so many tries|7
BINOMDIST|successes, trials, chance, cumulative|Chance of so many successes (older name)|7
CEILING|number, [step]|The number rounded up to a multiple of the step|0
CHAR|code|The character with that code (65 is A)|3
CHIDIST|x, freedom|Right-tail chi-squared chance (older name)|7
CHIINV|chance, freedom|Inverse of the right-tail chi-squared chance (older name)|7
CHISQ.DIST|x, freedom, cumulative|The chi-squared distribution|7
CHISQ.DIST.RT|x, freedom|Right-tail chi-squared chance|7
CHISQ.INV|chance, freedom|Inverse of the chi-squared distribution|7
CHISQ.INV.RT|chance, freedom|Inverse of the right-tail chi-squared chance|7
CHOOSE|index, value1, value2, ...|The value in that place of the list|5
CLEAN|text|The text without characters that can't be printed|3
CODE|text|The code of the first character|3
COLUMN|[cell]|The column number of a cell (or of this one)|9
COLUMNS|range|How many columns a range has|9
COMBIN|number, chosen|Ways to choose so many from a number, order not mattering|0
CONCAT|text1, [text2], ...|The texts joined together|3
CONCATENATE|text1, [text2], ...|The texts joined together|3
CONFIDENCE|alpha, deviation, size|Half the width of a confidence interval (older name)|7
CONFIDENCE.NORM|alpha, deviation, size|Half the width of a confidence interval (bell curve)|7
CONFIDENCE.T|alpha, deviation, size|Half the width of a confidence interval (Student's t)|7
CORREL|range1, range2|How closely two sets of numbers go together (-1 to 1)|8
COS|angle|Cosine of an angle in radians|0
COSH|number|Hyperbolic cosine|0
COUNT|value1, [value2], ...|How many numbers there are|1
COUNTA|value1, [value2], ...|How many cells aren't empty|1
COUNTBLANK|range|How many cells are empty|1
COUNTIF|range, test|How many cells pass a test such as \">10\" or \"apples\"|1
COUNTIFS|range1, test1, [range2, test2], ...|How many rows pass every test|1
COVAR|range1, range2|Covariance of a population (older name)|1
COVARIANCE.P|range1, range2|Covariance of a whole population|1
COVARIANCE.S|range1, range2|Covariance of a sample|1
CUMIPMT|rate, periods, loan, first, last, type|Interest paid on a loan between two periods|6
CUMPRINC|rate, periods, loan, first, last, type|Loan paid back between two periods|6
DATE|year, month, day|The date for a year, month and day|4
DATEDIF|start, end, unit|Whole years (\"Y\"), months (\"M\") or days (\"D\") between dates|4
DATEVALUE|text|The date written in a text|4
DAY|date|The day of the month (1 to 31)|4
DAYS|end, start|Days from one date to another|4
DAYS360|start, end, [european]|Days between dates counting 30 days a month|4
DB|cost, salvage, life, period, [months]|Depreciation by fixed-declining balance|6
DDB|cost, salvage, life, period, [factor]|Depreciation by double-declining balance|6
DEC2BIN|number, [places]|A number in binary|0
DEC2HEX|number, [places]|A number in hexadecimal|0
DEC2OCT|number, [places]|A number in octal|0
DECIMAL|text, base|A number written in another base as an ordinary one|0
DEGREES|radians|Radians turned into degrees|0
DEVSQ|number1, [number2], ...|Sum of squared distances from the average|1
DOLLAR|number, [decimals]|The number as money text, such as $1,234.57|3
EDATE|date, months|The date so many months on|4
EFFECT|nominal_rate, periods_a_year|The real yearly rate of a rate added so many times a year|6
EOMONTH|date, months|The last day of the month so many months on|4
ERF|x|The error function|7
ERFC|x|1 minus the error function|7
EVEN|number|Rounded away from zero to an even number|0
EXACT|text1, text2|TRUE if two texts are exactly the same (capitals count)|3
EXP|number|e to the power of the number|0
EXPON.DIST|x, rate, cumulative|The exponential distribution|7
EXPONDIST|x, rate, cumulative|The exponential distribution (older name)|7
FACT|number|1 x 2 x 3 x ... up to the number|0
FIND|find, within, [start]|Where a text first appears in another (capitals count)|3
FIXED|number, [decimals], [no_commas]|The number as text with fixed decimals|3
FLOOR|number, [step]|The number rounded down to a multiple of the step|0
FORECAST|x, known_ys, known_xs|The value at x on the straight line through the points|8
FORECAST.LINEAR|x, known_ys, known_xs|The value at x on the straight line through the points|8
FV|rate, periods, payment, [start], [type]|What savings come to after so many payments|6
GAMMALN|x|Logarithm of the gamma function|7
GAMMALN.PRECISE|x|Logarithm of the gamma function|7
GCD|number1, [number2], ...|The largest whole number that divides them all|0
GEOMEAN|number1, [number2], ...|The geometric mean|1
GROWTH|known_ys, [known_xs], [new_x]|The value at new_x on the exponential curve through the points|8
HARMEAN|number1, [number2], ...|The harmonic mean|1
HEX2DEC|hex|A hexadecimal number as an ordinary one|0
HLOOKUP|value, table, row, [nearest]|Find a value along the top row of a table, give one from below it|5
HOUR|time|The hour (0 to 23)|4
IF|test, if_true, [if_false]|One value if a test is TRUE, another if not|2
IFERROR|value, if_error|The value, or something else if it's an error|2
IFNA|value, if_na|The value, or something else if it's #N/A|2
IFS|test1, value1, [test2, value2], ...|The value for the first test that's TRUE|2
INDEX|range, row, [column]|The value at a row and column of a range|5
INT|number|Rounded down to a whole number|0
INTERCEPT|known_ys, known_xs|Where the straight line through the points crosses x = 0|8
IPMT|rate, period, periods, loan, [end], [type]|The interest part of one loan payment|6
IRR|values, [guess]|The rate of return of a series of payments|6
ISBLANK|value|TRUE if the cell is empty|9
ISERR|value|TRUE if it's an error other than #N/A|9
ISERROR|value|TRUE if it's any error|9
ISEVEN|number|TRUE if the number is even|9
ISFORMULA|cell|TRUE if the cell holds a formula|9
ISLOGICAL|value|TRUE if it's TRUE or FALSE|9
ISNA|value|TRUE if it's #N/A|9
ISNONTEXT|value|TRUE if it isn't text|9
ISNUMBER|value|TRUE if it's a number|9
ISODD|number|TRUE if the number is odd|9
ISOWEEKNUM|date|The week of the year by ISO 8601 (weeks start on Monday)|4
ISTEXT|value|TRUE if it's text|9
KURT|number1, [number2], ...|How peaked the numbers are (kurtosis)|1
LARGE|range, k|The k-th largest number|1
LCM|number1, [number2], ...|The smallest number they all divide into|0
LEFT|text, [count]|The first characters of a text|3
LEN|text|How many characters a text has|3
LINEST|known_ys, [known_xs], [const], [stats]|The straight line (or plane) that fits the points best|8
LN|number|Natural logarithm|0
LOG|number, [base]|Logarithm (base 10 unless another is given)|0
LOG10|number|Logarithm base 10|0
LOGEST|known_ys, [known_xs]|The growth factor of the exponential curve that fits the points|8
LOWER|text|The text in small letters|3
MATCH|value, range, [kind]|Where a value is in a row or column|5
MAX|number1, [number2], ...|The largest number|1
MAXA|value1, [value2], ...|The largest, counting words as 0 and TRUE as 1|1
MAXIFS|max_range, range1, test1, ...|The largest of the cells whose rows pass every test|1
MDETERM|matrix|The determinant of a square matrix|8
MEDIAN|number1, [number2], ...|The middle number|1
MID|text, start, count|Characters from the middle of a text|3
MIN|number1, [number2], ...|The smallest number|1
MINA|value1, [value2], ...|The smallest, counting words as 0 and TRUE as 1|1
MINIFS|min_range, range1, test1, ...|The smallest of the cells whose rows pass every test|1
MINUTE|time|The minute (0 to 59)|4
MINVERSE|matrix|The inverse of a square matrix|8
MMULT|matrix1, matrix2|Two matrices multiplied|8
MOD|number, divisor|What's left over after dividing|0
MODE|number1, [number2], ...|The number that comes up most often|1
MODE.SNGL|number1, [number2], ...|The number that comes up most often|1
MONTH|date|The month (1 to 12)|4
MROUND|number, multiple|Rounded to the nearest multiple|0
N|value|The value as a number (TRUE is 1, words 0)|9
NA|(nothing)|The error #N/A, for \"not available\"|9
NETWORKDAYS|start, end, [holidays]|Working days (Monday to Friday) between two dates|4
NOMINAL|effective_rate, periods_a_year|The yearly rate that, added so many times a year, gives the real rate|6
NORM.DIST|x, mean, deviation, cumulative|The bell curve (normal distribution)|7
NORM.INV|chance, mean, deviation|The x the bell curve reaches that chance at|7
NORM.S.DIST|z, [cumulative]|The standard bell curve|7
NORM.S.INV|chance|The z the standard bell curve reaches that chance at|7
NORMDIST|x, mean, deviation, cumulative|The bell curve (older name)|7
NORMINV|chance, mean, deviation|Inverse of the bell curve (older name)|7
NORMSDIST|z|The standard bell curve (older name)|7
NORMSINV|chance|Inverse of the standard bell curve (older name)|7
NOT|test|TRUE becomes FALSE and FALSE becomes TRUE|2
NOW|(nothing)|The date and time now|4
NPER|rate, payment, loan, [end], [type]|How many payments pay off a loan|6
NPV|rate, value1, [value2], ...|Net present value of future payments|6
NUMBERVALUE|text, [decimal_mark], [group_mark]|A number written in text, in any country's way|3
OCT2DEC|octal|An octal number as an ordinary one|0
ODD|number|Rounded away from zero to an odd number|0
OR|test1, [test2], ...|TRUE if any test is TRUE|2
PDURATION|rate, start, goal|Periods for an investment to grow to a goal|6
PEARSON|range1, range2|Pearson's correlation (-1 to 1)|8
PERCENTILE|range, k|The value below which that share of the numbers lie|1
PERCENTILE.INC|range, k|The value below which that share of the numbers lie|1
PERCENTRANK|range, x, [digits]|The share of the numbers below x|1
PERCENTRANK.INC|range, x, [digits]|The share of the numbers below x|1
PERMUT|number, chosen|Ways to choose so many from a number, in order|0
PI|(nothing)|3.14159265358979|0
PMT|rate, periods, loan, [end], [type]|The payment that pays off a loan|6
POISSON|count, mean, cumulative|The Poisson distribution (older name)|7
POISSON.DIST|count, mean, cumulative|The Poisson distribution|7
POWER|number, power|The number to a power|0
PPMT|rate, period, periods, loan, [end], [type]|The paying-back part of one loan payment|6
PRODUCT|number1, [number2], ...|The numbers multiplied together|0
PROPER|text|The text with Each Word Starting With A Capital|3
PV|rate, periods, payment, [end], [type]|What future payments are worth now|6
QUARTILE|range, quart|A quartile (0 to 4) of the numbers|1
QUARTILE.INC|range, quart|A quartile (0 to 4) of the numbers|1
QUOTIENT|number, divisor|The whole part of a division|0
RADIANS|degrees|Degrees turned into radians|0
RAND|(nothing)|A random number from 0 to 1|0
RANDBETWEEN|bottom, top|A random whole number between two|0
RANK|number, range, [order]|A number's place in a list (largest first)|1
RANK.AVG|number, range, [order]|A number's place in a list, ties sharing the average place|1
RANK.EQ|number, range, [order]|A number's place in a list (largest first)|1
RATE|periods, payment, loan, [end], [type], [guess]|The interest rate of a loan or saving|6
REPLACE|text, start, count, new|Part of a text replaced|3
REPT|text, times|The text repeated|3
RIGHT|text, [count]|The last characters of a text|3
ROMAN|number|The number as a Roman numeral|3
ROUND|number, digits|Rounded to so many decimals|0
ROUNDDOWN|number, digits|Rounded towards zero|0
ROUNDUP|number, digits|Rounded away from zero|0
ROW|[cell]|The row number of a cell (or of this one)|9
ROWS|range|How many rows a range has|9
RRI|periods, start, end|The yearly growth rate from one value to another|6
RSQ|known_ys, known_xs|How well the straight line fits (R squared, 0 to 1)|8
SEARCH|find, within, [start]|Where a text first appears in another (capitals don't count)|3
SECOND|time|The second (0 to 59)|4
SIGN|number|1 for positive, -1 for negative, 0 for zero|0
SIN|angle|Sine of an angle in radians|0
SINH|number|Hyperbolic sine|0
SKEW|number1, [number2], ...|How lopsided the numbers are (skewness)|1
SLN|cost, salvage, life|Straight-line depreciation for one period|6
SLOPE|known_ys, known_xs|The slope of the straight line through the points|8
SMALL|range, k|The k-th smallest number|1
SQRT|number|Square root|0
SQRTPI|number|Square root of the number times pi|0
STANDARDIZE|x, mean, deviation|How many deviations x is from the mean|7
STDEV|number1, [number2], ...|Standard deviation of a sample|1
STDEV.P|number1, [number2], ...|Standard deviation of a whole population|1
STDEV.S|number1, [number2], ...|Standard deviation of a sample|1
STDEVP|number1, [number2], ...|Standard deviation of a population (older name)|1
STEYX|known_ys, known_xs|Typical distance of the points from their straight line|8
SUBSTITUTE|text, old, new, [which]|Text with one piece swapped for another|3
SUBTOTAL|kind, range1, [range2], ...|A sum (9), average (1), count (2) ... leaving out other subtotals|0
SUM|number1, [number2], ...|The numbers added up|0
SUMIF|range, test, [sum_range]|The sum of the cells that pass a test such as \">10\"|0
SUMIFS|sum_range, range1, test1, ...|The sum of the cells whose rows pass every test|0
SUMPRODUCT|range1, [range2], ...|Ranges multiplied cell by cell, then added up|0
SUMSQ|number1, [number2], ...|The squares of the numbers added up|0
SWITCH|value, match1, result1, ..., [default]|The result for the first match|2
SYD|cost, salvage, life, period|Sum-of-years'-digits depreciation|6
T|value|The value if it's text, otherwise nothing|3
T.DIST|x, freedom, cumulative|Student's t distribution|7
T.DIST.2T|x, freedom|Two-tailed Student's t chance|7
T.DIST.RT|x, freedom|Right-tailed Student's t chance|7
T.INV|chance, freedom|Inverse of Student's t distribution|7
T.INV.2T|chance, freedom|Inverse of the two-tailed Student's t chance|7
TAN|angle|Tangent of an angle in radians|0
TANH|number|Hyperbolic tangent|0
TDIST|x, freedom, tails|Student's t chance (older name)|7
TEXT|value, format|A number as text in a format such as \"0.00\" or \"d mmm yyyy\"|3
TEXTAFTER|text, delimiter, [which]|The text after a delimiter|3
TEXTBEFORE|text, delimiter, [which]|The text before a delimiter|3
TEXTJOIN|delimiter, skip_empty, text1, ...|Texts joined with a delimiter between|3
TIME|hour, minute, second|A time of day|4
TIMEVALUE|text|The time of day written in a text|4
TINV|chance, freedom|Inverse two-tailed Student's t (older name)|7
TODAY|(nothing)|Today's date|4
TRANSPOSE|range|Rows turned into columns|8
TREND|known_ys, [known_xs], [new_xs], [const]|Values on the straight line that fits the points best|8
TRIM|text|The text without extra spaces|3
TRIMMEAN|range, share|The average leaving out a share of the highest and lowest|1
TRUNC|number, [digits]|The number cut short (no rounding)|0
TYPE|value|1 number, 2 text, 4 TRUE/FALSE, 16 error, 64 range|9
UNICHAR|code|The Unicode character with that code|3
UNICODE|text|The Unicode code of the first character|3
UPPER|text|The text in capitals|3
VALUE|text|A number written in text|3
VAR|number1, [number2], ...|Variance of a sample|1
VAR.P|number1, [number2], ...|Variance of a whole population|1
VAR.S|number1, [number2], ...|Variance of a sample|1
VARP|number1, [number2], ...|Variance of a population (older name)|1
VLOOKUP|value, table, column, [nearest]|Find a value down the first column of a table, give one beside it|5
WEEKDAY|date, [kind]|The day of the week (1 Sunday ... 7 Saturday)|4
WEEKNUM|date, [kind]|The week of the year|4
WORKDAY|start, days, [holidays]|The date so many working days on|4
XIRR|values, dates, [guess]|The rate of return of payments on any dates|6
XLOOKUP|value, look_in, give_from, [if_none]|Find a value in one range, give the one at the same place in another|5
XNPV|rate, values, dates|Net present value of payments on any dates|6
XOR|test1, [test2], ...|TRUE if an odd number of tests are TRUE|2
YEAR|date|The year|4
YEARFRAC|start, end, [basis]|The share of a year between two dates|4
";

/// One function's help.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Help {
    pub name: &'static str,
    pub args: &'static str,
    pub what: &'static str,
    pub kind: usize,
}

fn parse(line: &'static str) -> Option<Help> {
    let mut p = line.split('|');
    let (name, args, what, kind) = (p.next()?, p.next()?, p.next()?, p.next()?.trim().parse().ok()?);
    Some(Help { name, args, what, kind })
}

/// Every function's help, in alphabetical order.
pub fn all() -> impl Iterator<Item = Help> {
    TABLE.lines().filter_map(parse)
}

pub fn get(name: &str) -> Option<Help> {
    all().find(|h| h.name.eq_ignore_ascii_case(name))
}

/// The functions whose names start with `prefix` (capitals don't matter), most-used first
/// among equals: SUM before SUMIF.
pub fn starting(prefix: &str) -> alloc::vec::Vec<Help> {
    let mut v: alloc::vec::Vec<Help> = all().filter(|h| h.name.len() >= prefix.len() && h.name[..prefix.len()].eq_ignore_ascii_case(prefix)).collect();
    v.sort_by_key(|h| (h.name.len(), h.name));
    v
}

/// What's being typed in a formula with the caret at `caret` (characters): the function
/// name being typed there (letters, digits and dots since the last operator), and the
/// function whose brackets the caret is inside with which of its arguments (from 0) it's in.
pub fn context(formula: &str, caret: usize) -> (Option<alloc::string::String>, Option<(alloc::string::String, usize)>) {
    let chars: alloc::vec::Vec<char> = formula.chars().take(caret).collect();
    // Inside quotes nothing is a name.
    let mut quoted = false;
    let mut stack: alloc::vec::Vec<(alloc::string::String, usize)> = alloc::vec::Vec::new();
    let mut word = alloc::string::String::new();
    for &c in &chars {
        if c == '"' {
            quoted = !quoted;
            word.clear();
            continue;
        }
        if quoted {
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            word.push(c);
            continue;
        }
        match c {
            '(' => stack.push((core::mem::take(&mut word).to_ascii_uppercase(), 0)),
            ')' => {
                stack.pop();
                word.clear();
            }
            ',' => {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
                word.clear();
            }
            _ => word.clear(),
        }
    }
    let typing = if !quoted && !word.is_empty() && word.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && !(word.chars().any(|c| c.is_ascii_digit()) && super::sheet::parse_cell(&word).is_some()) {
        Some(word)
    } else {
        None
    };
    let inside = stack.into_iter().rev().find(|(n, _)| !n.is_empty() && get(n).is_some());
    (typing, inside)
}
