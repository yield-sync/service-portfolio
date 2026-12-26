use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;

use crate::error::{ ApiError, ApiResult };


/**
* One security from service-security's `POST /security/batch`
*/
#[derive(Debug, Deserialize)]
pub struct SecurityDetail
{
	pub cik: String,

	/// Main ticker; null if the security has none
	pub ticker: Option<String>,
	pub exchange: Option<String>,

	/// Null when service-security sends none
	pub price: Option<Decimal>,
}


/**
* Asks service-security for securities' tickers and prices, so this service never reads the `security` tables. Every
* call sends service-security's key as `Authorization: Bearer <key>`.
*/
#[derive(Clone)]
pub struct ServiceSecurity
{
	http: reqwest::Client,
	/// e.g. http://service-security.railway.internal:8080
	url: Arc<str>,
	key: Arc<str>,
}


impl ServiceSecurity
{
	pub fn new(url: &str, key: &str) -> Result<Self, reqwest::Error>
	{
		let http: reqwest::Client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;

		Ok(ServiceSecurity { http, url: Arc::from(url.trim_end_matches('/')), key: Arc::from(key) })
	}

	/**
	* @param ciks {&[String]} At most 500 (a portfolio holds at most 150 positions)
	* @returns every security service-security has for these CIKs. Asks nothing when the list is empty.
	*/
	pub async fn securities(&self, ciks: &[String]) -> ApiResult<Vec<SecurityDetail>>
	{
		if ciks.is_empty()
		{
			return Ok(Vec::new());
		}

		let response = self.http.post(format!("{}/security/batch", self.url)).bearer_auth(&*self.key).json(
			&json!({ "ciks": ciks })
		).send().await.map_err(
			|error|
			{
				eprintln!("service-security request failed: {}", error);

				ApiError::ServiceUnavailable("Security service is unavailable".to_string())
			}
		)?;

		if response.status() != StatusCode::OK
		{
			eprintln!(
				"service-security answered {} for /security/batch (check APP__SERVICE_SECURITY__KEY on a 401)",
				response.status(),
			);

			return Err(ApiError::ServiceUnavailable("Security service is unavailable".to_string()));
		}

		response.json().await.map_err(
			|error| ApiError::Internal(format!("service-security sent an unreadable response: {}", error))
		)
	}
}


#[cfg(test)]
mod tests
{
	use super::*;


	#[test]
	fn a_security_without_a_price_can_be_read()
	{
		let security: SecurityDetail = serde_json::from_value(
			json!({ "cik": "320193", "ticker": "AAPL", "exchange": "Nasdaq" })
		).unwrap();

		assert_eq!(security.price, None);
	}
}
