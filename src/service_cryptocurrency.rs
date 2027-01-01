use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;

use crate::error::{ ApiError, ApiResult };


/**
* One cryptocurrency from service-cryptocurrency's `POST /cryptocurrency/batch`
*/
#[derive(Debug, Deserialize)]
pub struct CryptocurrencyDetail
{
	pub coingecko_id: String,
	pub symbol: String,

	/// USD; null when service-cryptocurrency has none
	pub price: Option<Decimal>,
}


/**
* Asks service-cryptocurrency for cryptocurrencies' symbols, so this service never reads the `cryptocurrency` table.
* Every call sends service-cryptocurrency's key as `Authorization: Bearer <key>`.
*/
#[derive(Clone)]
pub struct ServiceCryptocurrency
{
	http: reqwest::Client,
	/// e.g. http://service-cryptocurrency.railway.internal:8080
	url: Arc<str>,
	key: Arc<str>,
}


impl ServiceCryptocurrency
{
	pub fn new(url: &str, key: &str) -> Result<Self, reqwest::Error>
	{
		let http: reqwest::Client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;

		Ok(ServiceCryptocurrency { http, url: Arc::from(url.trim_end_matches('/')), key: Arc::from(key) })
	}

	/**
	* @param coingecko_ids {&[String]} At most 500 (a portfolio holds at most 150 positions)
	* @returns every cryptocurrency service-cryptocurrency has for these ids. Asks nothing when the list is empty.
	*/
	pub async fn cryptocurrencies(&self, coingecko_ids: &[String]) -> ApiResult<Vec<CryptocurrencyDetail>>
	{
		if coingecko_ids.is_empty()
		{
			return Ok(Vec::new());
		}

		let response = self.http.post(format!("{}/cryptocurrency/batch", self.url)).bearer_auth(&*self.key).json(
			&json!({ "coingecko_ids": coingecko_ids })
		).send().await.map_err(
			|error|
			{
				eprintln!("service-cryptocurrency request failed: {}", error);

				ApiError::ServiceUnavailable("Cryptocurrency service is unavailable".to_string())
			}
		)?;

		if response.status() != StatusCode::OK
		{
			eprintln!(
				"service-cryptocurrency answered {} (check APP__SERVICE_CRYPTOCURRENCY__KEY on a 401)",
				response.status(),
			);

			return Err(ApiError::ServiceUnavailable("Cryptocurrency service is unavailable".to_string()));
		}

		response.json().await.map_err(
			|error| ApiError::Internal(format!("service-cryptocurrency sent an unreadable response: {}", error))
		)
	}
}
