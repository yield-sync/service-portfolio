/*
* CIK formats differ by source: SEC submissions (written by the database-security-synchronizer) use the unpadded
* number ("320193") while Massive and old data use the 10-digit zero-padded form ("0000320193").
*/


/**
* @returns the CIK without leading zeros (SEC submissions format), or None if it is not numeric
*/
pub fn normalize_cik(cik: &str) -> Option<String>
{
	let trimmed: &str = cik.trim();

	if trimmed.is_empty() || trimmed.len() > 12 || !trimmed.chars().all(|c| c.is_ascii_digit())
	{
		return None;
	}

	let normalized: &str = trimmed.trim_start_matches('0');

	Some(if normalized.is_empty() { "0".to_string() } else { normalized.to_string() })
}

/**
* @param cik {&str} padded or unpadded
* @returns the unpadded and 10-digit padded forms, for `WHERE cik IN (?, ?)` lookups
*/
pub fn cik_variants(cik: &str) -> (String, String)
{
	let trimmed: &str = cik.trim().trim_start_matches('0');
	let unpadded: String = if trimmed.is_empty() { "0".to_string() } else { trimmed.to_string() };

	let padded: String = format!("{:0>10}", unpadded);

	(unpadded, padded)
}


#[cfg(test)]
mod tests
{
	use super::*;


	#[test]
	fn normalizes_padded_and_unpadded()
	{
		assert_eq!(normalize_cik("0000320193").as_deref(), Some("320193"));
		assert_eq!(normalize_cik(" 320193 ").as_deref(), Some("320193"));
		assert_eq!(normalize_cik("0000").as_deref(), Some("0"));
		assert_eq!(normalize_cik("abc"), None);
		assert_eq!(normalize_cik(""), None);
		assert_eq!(cik_variants("320193"), ("320193".to_string(), "0000320193".to_string()));
		assert_eq!(cik_variants("0000320193"), ("320193".to_string(), "0000320193".to_string()));
	}
}
