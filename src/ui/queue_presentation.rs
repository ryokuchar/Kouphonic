//! GPL-3.0-only. Pre-allocation admission for disconnected Queue projections.
//! These borrowed values carry opaque application identities, not database IDs.
pub const MAX_CHOICES: usize = 17;
pub const MAX_USERS: usize = 16;
pub const MAX_ROWS: usize = 128;
pub const MAX_PAGE_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy)]
pub struct Choice<'a> {
    pub token: &'a str,
    pub name: &'a str,
    pub temporary: bool,
}
#[derive(Clone, Copy)]
pub struct Track<'a> {
    pub token: &'a str,
    pub title: &'a str,
    pub relative_number: &'a str,
    pub current: bool,
}
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionError {
    Count,
    Identity,
    Text,
    Current,
}
fn token(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && !value.contains('\0')
}
pub fn admit_catalog(choices: &[Choice<'_>], revision: &str) -> Result<(), AdmissionError> {
    if choices.len() > MAX_CHOICES
        || choices.iter().filter(|row| !row.temporary).count() > MAX_USERS
        || choices.iter().filter(|row| row.temporary).count() > 1
    {
        return Err(AdmissionError::Count);
    }
    if !token(revision)
        || choices.iter().enumerate().any(|(index, row)| {
            !token(row.token) || choices[..index].iter().any(|old| old.token == row.token)
        })
    {
        return Err(AdmissionError::Identity);
    }
    if choices.iter().any(|row| {
        row.name.len() > 512 || row.name.chars().count() > 128 || row.name.contains('\0')
    }) {
        return Err(AdmissionError::Text);
    }
    Ok(())
}
pub fn admit_page(rows: &[Track<'_>], has_current: bool) -> Result<(), AdmissionError> {
    if rows.len() > MAX_ROWS {
        return Err(AdmissionError::Count);
    }
    let mut bytes = 0usize;
    let mut current = 0;
    for (index, row) in rows.iter().enumerate() {
        if !token(row.token) || rows[..index].iter().any(|old| old.token == row.token) {
            return Err(AdmissionError::Identity);
        }
        bytes = bytes.saturating_add(row.token.len() + row.title.len() + row.relative_number.len());
        if row.title.len() > 4096
            || row.relative_number.len() > 32
            || row.title.contains('\0')
            || row.relative_number.contains('\0')
            || bytes > MAX_PAGE_BYTES
        {
            return Err(AdmissionError::Text);
        }
        current += usize::from(row.current);
    }
    // A current item can be outside this page. No local row/rank inference.
    if current > 1 || (!has_current && current != 0) {
        return Err(AdmissionError::Current);
    }
    Ok(())
}
