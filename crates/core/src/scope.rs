//! What the insights are about: which files are code, how much of the history counts, and from which size on a
//! function is long or complex.

use anyhow::Result;
use jiff::Timestamp;

use crate::docs::is_noise;
use crate::facts::Facts;

/// The most lines of a function in each class but the last, as the Software Improvement Group has them.
pub const LENGTHS: [usize; 3] = [15, 30, 60];
/// The same for its cyclomatic complexity.
pub const COMPLEXITIES: [usize; 3] = [5, 10, 25];
/// The same for its cognitive complexity. SonarQube allows 15, and 25 in languages like C.
pub const COGNITIVE: [usize; 3] = [5, 15, 25];
/// With fewer changes, a file says nothing about habits. Code Maat has the same limit.
pub const CHANGES: usize = 5;
/// How much of the history counts, back from the latest commit.
const SECONDS: i64 = 365 * 86_400;
/// Larger files are data, or written by a program.
pub(crate) const LARGE: u64 = 1 << 20;

/// Which of the four classes with these limits a value is in.
pub fn class(value: usize, limits: [usize; 3]) -> usize {
    limits.iter().filter(|limit| value > **limit).count()
}

/// From when on the history counts. `None` without commits.
pub(crate) fn since(facts: &Facts) -> Result<Option<Timestamp>> {
    let latest = facts.git.as_ref().and_then(|git| git.commits.first());
    let since = latest.map(|latest| Timestamp::from_second(latest.time.as_second() - SECONDS));
    Ok(since.transpose()?)
}

/// Whether a file with this path has code that is the project's own.
pub(crate) fn is_code(path: &str) -> bool {
    code_metrics::is_code(path) && !path.split('/').any(is_noise)
}

/// The same for one that names a package of the project.
pub(crate) fn is_manifest(path: &str) -> bool {
    code_metrics::is_manifest(path) && !path.split('/').any(is_noise)
}
