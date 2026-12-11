//! GPL-3.0-only. Allocation-free admission for disconnected playlist surfaces.
//! The binding owns model pages and capture lifetime; no playlist state lives here.
pub const MAX_ROWS: usize = 128;
pub const MAX_PAGE_BYTES: usize = 256 * 1024;
pub const MAX_TOKEN_BYTES: usize = 128;
pub const MAX_NAME_SCALARS: usize = 128;
pub const MAX_NAME_BYTES: usize = 512;

#[derive(Clone, Copy)]
pub struct Row<'a> {
    pub token: &'a str,
    pub name: &'a str,
    pub count: Option<u64>,
    pub ready: bool,
}
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionError {
    Count,
    Identity,
    Name,
    Bytes,
}

pub fn valid_token(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_TOKEN_BYTES && !value.contains('\0')
}
/// Trim without allocating. Collection-name limits plus a raw-draft byte limit.
pub fn normalized_name(value: &str) -> Option<&str> {
    // Bound raw editor input too; a huge whitespace draft cannot hide allocation.
    if value.len() > MAX_NAME_BYTES {
        return None;
    }
    let value = value.trim();
    (!value.is_empty() && !value.contains('\0') && value.chars().count() <= MAX_NAME_SCALARS)
        .then_some(value)
}
pub fn admit_page(rows: &[Row<'_>], revision: &str) -> Result<(), AdmissionError> {
    if rows.len() > MAX_ROWS {
        return Err(AdmissionError::Count);
    }
    if !valid_token(revision) {
        return Err(AdmissionError::Identity);
    }
    let mut bytes = 0usize;
    for (index, row) in rows.iter().enumerate() {
        if row.ready
            && (!valid_token(row.token)
                || rows[..index]
                    .iter()
                    .any(|old| old.ready && old.token == row.token))
        {
            return Err(AdmissionError::Identity);
        }
        if row.name.len() > MAX_NAME_BYTES
            || row.name.contains('\0')
            || row.name.chars().count() > MAX_NAME_SCALARS
            || (row.ready && normalized_name(row.name) != Some(row.name))
        {
            return Err(AdmissionError::Name);
        }
        if row.token.len() > MAX_TOKEN_BYTES {
            return Err(AdmissionError::Identity);
        }
        // At most 20 decimal bytes, including a prior delegate's count text.
        // Reserve both copies even while the nullable SQL count is unknown.
        bytes = bytes.saturating_add(row.token.len() + row.name.len() + 40);
        if bytes > MAX_PAGE_BYTES {
            return Err(AdmissionError::Bytes);
        }
    }
    Ok(())
}
