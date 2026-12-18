use axum::async_trait;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;

use crate::error::ApiError;
use crate::AppState;


/**
* The user a request is for. server checks the user's login and then calls this service with the service key and the
* user's id in `X-User-Id`. A request without the right key is rejected, so nothing else on the network can act as a
* user.
*/
pub struct ServiceUser(pub i32);


#[async_trait]
impl FromRequestParts<AppState> for ServiceUser
{
	type Rejection = ApiError;


	async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection>
	{
		let key: &str = parts.headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(
			|v| v.strip_prefix("Bearer ")
		).map(
			str::trim
		).ok_or_else(
			|| ApiError::unauthorized("Missing or invalid Authorization header")
		)?;

		// Compare every byte so the time taken doesn't reveal how much of the key matched
		let matches: bool = key.len() == state.service_key.len() && key.bytes().zip(state.service_key.bytes()).fold(
			0u8,
			|difference, (a, b)| difference | (a ^ b),
		) == 0;

		if !matches
		{
			return Err(ApiError::unauthorized("Invalid service key"));
		}

		let user_id: i32 = parts.headers.get("x-user-id").and_then(|v| v.to_str().ok()).and_then(
			|v| v.trim().parse::<i32>().ok()
		).ok_or_else(
			|| ApiError::bad_request("Missing or invalid X-User-Id header")
		)?;

		Ok(ServiceUser(user_id))
	}
}
