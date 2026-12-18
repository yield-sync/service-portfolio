/**
* Views, dropped and created again on every start so edits here always reach the database.
*
* This service has none now. v_position_detail read the asset, security and cryptocurrency tables directly; a
* portfolio's details now come from service-asset, service-security and service-cryptocurrency, so it is only dropped.
*/
pub static RECREATED: &[&str] = &[
	r#"DROP VIEW IF EXISTS v_position_detail;"#,
];
