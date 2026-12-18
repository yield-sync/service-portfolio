use chrono::{ NaiveDateTime, SecondsFormat };
use serde::Serializer;


/**
* The pool sets the session time zone to UTC, so DATETIME values are UTC. Serialize them as RFC 3339 with "Z".
*/
pub fn ser_utc<S: Serializer>(value: &NaiveDateTime, serializer: S) -> Result<S::Ok, S::Error>
{
	serializer.serialize_str(&value.and_utc().to_rfc3339_opts(SecondsFormat::Secs, true))
}

pub fn ser_utc_option<S: Serializer>(value: &Option<NaiveDateTime>, serializer: S) -> Result<S::Ok, S::Error>
{
	match value
	{
		Some(v) => ser_utc(v, serializer),
		None => serializer.serialize_none(),
	}
}
