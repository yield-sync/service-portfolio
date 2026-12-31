use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;


/**
* One asset from service-candle's `POST /candles/changes`
*/
#[derive(Debug, Clone, Deserialize)]
pub struct AssetPrice
{
	pub asset_id: i32,
	pub price: Decimal,

	/// Percent gained over each timeframe (minutes); null when there is no candle that old
	pub changes: BTreeMap<String, Option<Decimal>>,
}


/**
* Asks service-candle for latest prices, so this service never reads `asset_candle`. Every call sends service-candle's
* key as `Authorization: Bearer <key>`.
*/
#[derive(Clone)]
pub struct ServiceCandle
{
	http: reqwest::Client,
	/// e.g. http://service-candle.railway.internal:8080
	url: Arc<str>,
	key: Arc<str>,
}


impl ServiceCandle
{
	pub fn new(url: &str, key: &str) -> Result<Self, reqwest::Error>
	{
		let http: reqwest::Client = reqwest::Client::builder().timeout(Duration::from_secs(5)).build()?;

		Ok(ServiceCandle { http, url: Arc::from(url.trim_end_matches('/')), key: Arc::from(key) })
	}

	/**
	* @param asset_ids {&[i32]} At most 500
	* @returns the price of every asset that has candles. Empty if service-candle cannot answer: prices are extra
	* information, so the caller still shows its page without them.
	*/
	pub async fn prices(&self, asset_ids: &[i32]) -> Vec<AssetPrice>
	{
		if asset_ids.is_empty()
		{
			return Vec::new();
		}

		let response = self.http.post(format!("{}/candles/changes", self.url)).bearer_auth(&*self.key).json(
			&json!({ "asset_ids": asset_ids })
		).send().await;

		let response = match response
		{
			Ok(response) if response.status() == StatusCode::OK => response,
			Ok(response) =>
			{
				eprintln!(
					"service-candle answered {} for /candles/changes (check APP__SERVICE_CANDLE__KEY on a 401)",
					response.status(),
				);

				return Vec::new();
			}
			Err(error) =>
			{
				eprintln!("service-candle request failed: {}", error);

				return Vec::new();
			}
		};

		response.json().await.unwrap_or_else(
			|error|
			{
				eprintln!("service-candle sent an unreadable response: {}", error);

				Vec::new()
			}
		)
	}
}
