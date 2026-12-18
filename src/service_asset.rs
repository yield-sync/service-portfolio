use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::json;

use crate::error::{ ApiError, ApiResult };


#[derive(Deserialize)]
struct AssetResponse
{
	asset_id: i32,
}

/**
* One asset from service-asset's `POST /asset/batch`
*/
#[derive(Debug, Deserialize)]
pub struct AssetDetail
{
	pub asset_id: i32,
	#[serde(rename = "type")]
	pub asset_type: String,
	pub name: String,
	pub sector: String,
	pub industry: String,

	/// Securities only
	pub cik: Option<String>,

	/// Cryptocurrencies only
	pub coingecko_id: Option<String>,
}


/**
* Asks service-asset for asset ids, so this service never reads the `asset`, `security` or `cryptocurrency` tables to
* find one. Every call sends service-asset's key as `Authorization: Bearer <key>`.
*/
#[derive(Clone)]
pub struct ServiceAsset
{
	http: reqwest::Client,
	/// e.g. http://service-asset.railway.internal:8080
	url: Arc<str>,
	key: Arc<str>,
}


impl ServiceAsset
{
	pub fn new(url: &str, key: &str) -> Result<Self, reqwest::Error>
	{
		let http: reqwest::Client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;

		Ok(ServiceAsset { http, url: Arc::from(url.trim_end_matches('/')), key: Arc::from(key) })
	}

	/**
	* @param path {&str} `/asset/<id>`, `/asset/security/<cik>` or `/asset/cryptocurrency/<coingecko id>`
	* @returns the asset id, or None if service-asset has no such asset (404)
	*/
	pub async fn asset_id(&self, path: &str) -> ApiResult<Option<i32>>
	{
		let response = self.http.get(format!("{}{}", self.url, path)).bearer_auth(&*self.key).send().await.map_err(
			|error|
			{
				eprintln!("service-asset request failed: {}", error);

				ApiError::ServiceUnavailable("Asset service is unavailable".to_string())
			}
		)?;

		match response.status()
		{
			StatusCode::OK =>
			{
				let asset: AssetResponse = response.json().await.map_err(
					|error| ApiError::Internal(format!("service-asset sent an unreadable response: {}", error))
				)?;

				Ok(Some(asset.asset_id))
			}
			StatusCode::NOT_FOUND => Ok(None),
			status =>
			{
				eprintln!("service-asset answered {} for {} (check APP__SERVICE_ASSET__KEY on a 401)", status, path);

				Err(ApiError::ServiceUnavailable("Asset service is unavailable".to_string()))
			}
		}
	}

	/**
	* @param asset_ids {&[i32]} At most 500 (a portfolio holds at most 150 positions)
	* @returns every asset service-asset has for these ids. Asks nothing when the list is empty.
	*/
	pub async fn assets(&self, asset_ids: &[i32]) -> ApiResult<Vec<AssetDetail>>
	{
		if asset_ids.is_empty()
		{
			return Ok(Vec::new());
		}

		let response = self.http.post(format!("{}/asset/batch", self.url)).bearer_auth(&*self.key).json(
			&json!({ "asset_ids": asset_ids })
		).send().await.map_err(
			|error|
			{
				eprintln!("service-asset request failed: {}", error);

				ApiError::ServiceUnavailable("Asset service is unavailable".to_string())
			}
		)?;

		if response.status() != StatusCode::OK
		{
			eprintln!(
				"service-asset answered {} for /asset/batch (check APP__SERVICE_ASSET__KEY on a 401)",
				response.status(),
			);

			return Err(ApiError::ServiceUnavailable("Asset service is unavailable".to_string()));
		}

		response.json().await.map_err(
			|error| ApiError::Internal(format!("service-asset sent an unreadable response: {}", error))
		)
	}
}


#[cfg(test)]
mod tests
{
	use axum::http::{ HeaderMap, StatusCode as AxumStatusCode };
	use axum::routing::get;
	use axum::{ Json, Router };
	use serde_json::{ json, Value };
	use tokio::net::TcpListener;

	use super::*;


	/**
	* A stand-in service-asset on a random port: asset 7 exists, anything else is 404, a wrong key is 401
	*/
	async fn fake_service_asset() -> String
	{
		async fn lookup(headers: HeaderMap) -> Result<Json<Value>, AxumStatusCode>
		{
			if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer asset-key")
			{
				return Err(AxumStatusCode::UNAUTHORIZED);
			}

			Ok(Json(json!({ "asset_id": 7 })))
		}

		let app: Router = Router::new().route("/asset/7", get(lookup)).route(
			"/asset/security/320193",
			get(lookup)
		);

		let listener: TcpListener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();

		tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

		format!("http://{}", address)
	}

	#[tokio::test]
	async fn returns_the_asset_id_or_none()
	{
		let url: String = fake_service_asset().await;

		let service_asset: ServiceAsset = ServiceAsset::new(&url, "asset-key").unwrap();

		assert_eq!(service_asset.asset_id("/asset/7").await.unwrap(), Some(7));
		assert_eq!(service_asset.asset_id("/asset/security/320193").await.unwrap(), Some(7));
		assert_eq!(service_asset.asset_id("/asset/8").await.unwrap(), None);
	}

	#[tokio::test]
	async fn wrong_key_or_service_down_is_503()
	{
		let url: String = fake_service_asset().await;

		let wrong_key: ServiceAsset = ServiceAsset::new(&url, "wrong-key").unwrap();

		assert!(matches!(wrong_key.asset_id("/asset/7").await, Err(ApiError::ServiceUnavailable(_))));

		let down: ServiceAsset = ServiceAsset::new("http://127.0.0.1:1", "asset-key").unwrap();

		assert!(matches!(down.asset_id("/asset/7").await, Err(ApiError::ServiceUnavailable(_))));
	}
}
