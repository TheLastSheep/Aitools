//! Bounded compiled media regex bank.

use std::{collections::HashMap, sync::Arc};

use once_cell::sync::Lazy;
use parking_lot::RwLock;
use regex::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};

use super::media_content::{FilesRule, NamePattern};

const MAX_FILE_REGEX_CACHE_ENTRIES: usize = 2048;
static FILE_REGEX_CACHE: Lazy<RwLock<HashMap<String, Option<String>>>> =
    Lazy::new(|| RwLock::new(HashMap::with_capacity(256)));

/// Compile only file-name slash literals, preserving the caller's substring fallback.
pub(super) fn file_expression(pattern: &str) -> Option<String> {
    if let Some(cached) = FILE_REGEX_CACHE.read().get(pattern) {
        return cached.clone();
    }
    let expression = prepare_file_expression(pattern);
    let mut cache = FILE_REGEX_CACHE.write();
    if cache.len() >= MAX_FILE_REGEX_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(pattern.to_owned(), expression.clone());
    expression
}

fn prepare_file_expression(pattern: &str) -> Option<String> {
    let (body, flags) = parse_file_literal(pattern)?;
    let body = super::js_regex_digits::normalize(body, flags.contains('u'))?;
    let modifiers: String = ['i', 'm']
        .into_iter()
        .filter(|flag| flags.contains(*flag))
        .collect();
    let expression = if flags.contains('y') {
        format!(r"\A(?{modifiers}:{body})")
    } else {
        format!("(?{modifiers}:{body})")
    };
    // Unsupported syntax still takes the literal path. The aggregate bank
    // separately enforces its compilation and evaluation budgets.
    Regex::new(&expression).ok()?;
    Some(expression)
}

fn parse_file_literal(pattern: &str) -> Option<(&str, &str)> {
    let (body, flags) = pattern.strip_prefix('/')?.rsplit_once('/')?;
    if body.is_empty()
        || body
            .chars()
            .any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
    {
        return None;
    }
    let mut seen = 0u8;
    for flag in flags.chars() {
        let bit = match flag {
            'g' => 1,
            'i' => 2,
            'm' => 4,
            'u' => 8,
            'y' => 16,
            _ => return None,
        };
        if seen & bit != 0 {
            return None;
        }
        seen |= bit;
    }
    Some((body, flags))
}

#[derive(Clone, Debug)]
pub(super) struct MediaRegexBank {
    patterns: HashMap<String, usize>,
    compiled: Result<CompiledBank, ()>,
}

#[derive(Clone, Debug)]
enum CompiledBank {
    Small(Vec<Regex>),
    Set(RegexSet),
}

impl MediaRegexBank {
    pub(super) fn build<'a>(rules: impl Iterator<Item = &'a Arc<FilesRule>>) -> Self {
        let mut expressions = rules
            .filter_map(|rule| match &rule.pattern {
                Some(NamePattern::Regex { expression, .. }) => Some(expression.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        expressions.sort_unstable();
        expressions.dedup();
        Self::from_expressions(expressions, 8 * 1024 * 1024)
    }

    fn from_expressions(expressions: Vec<String>, program_limit: usize) -> Self {
        let compiled = if expressions.len() <= 8 {
            let divisor = expressions.len().max(1);
            expressions
                .iter()
                .map(|expression| {
                    RegexBuilder::new(expression)
                        .size_limit(program_limit / divisor)
                        .dfa_size_limit(4 * 1024 * 1024 / divisor)
                        .build()
                        .map_err(|_| ())
                })
                .collect::<Result<Vec<_>, _>>()
                .map(CompiledBank::Small)
        } else {
            RegexSetBuilder::new(&expressions)
                .size_limit(program_limit)
                .dfa_size_limit(4 * 1024 * 1024)
                .build()
                .map(CompiledBank::Set)
                .map_err(|_| ())
        };
        Self {
            patterns: expressions
                .into_iter()
                .enumerate()
                .map(|(index, expression)| (expression, index))
                .collect(),
            compiled,
        }
    }

    pub(super) fn pattern_count(&self) -> usize {
        self.patterns.len()
    }

    pub(super) fn match_names(&self, names: &[&str]) -> crate::Result<Vec<bool>> {
        let compiled = self.compiled.as_ref().map_err(|_| {
            crate::AitoolsError::BudgetExceeded(
                "MEDIA_MATCH_WORK_BUDGET: rules exceed 8 MiB compile budget".into(),
            )
        })?;
        match compiled {
            CompiledBank::Small(regexes) => Ok(regexes
                .iter()
                .map(|regex| names.iter().all(|name| regex.is_match(name)))
                .collect()),
            CompiledBank::Set(compiled) => {
                let mut passed = vec![true; self.patterns.len()];
                for name in names {
                    let matches = compiled.matches(name);
                    if matches.matched_all() {
                        continue;
                    }
                    for (index, passed) in passed.iter_mut().enumerate() {
                        *passed &= matches.matched(index);
                    }
                }
                Ok(passed)
            }
        }
    }

    pub(super) fn passed(&self, expression: &str, matches: &[bool]) -> bool {
        self.patterns
            .get(expression)
            .is_some_and(|index| matches.get(*index) == Some(&true))
    }
}
