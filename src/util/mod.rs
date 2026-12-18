pub mod cik;
pub mod time;


/**
* Trim + lowercase a CoinGecko id and allow only [a-z0-9_-]
*/
pub fn sanitize_coingecko_id(input: &str) -> Option<String>
{
	let id: String = input.trim().to_lowercase();

	if id.is_empty() || id.len() > 255 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
	{
		return None;
	}

	Some(id)
}
