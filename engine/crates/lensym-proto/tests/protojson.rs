use lensym_proto::v1::Scenario;
use prost::Message;

const FIXTURE: &str = include_str!("fixtures/scenario.json");

#[test]
fn scenario_round_trips_through_protojson_and_binary() {
    let input: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    let scenario: Scenario = serde_json::from_value(input.clone()).unwrap();

    assert_eq!(scenario.assets.len(), 2);
    assert_eq!(scenario.horizon_ms, 86_400_000);
    assert_eq!(
        scenario.assets[0]
            .price_process
            .as_ref()
            .unwrap()
            .shocks
            .len(),
        1
    );

    // The fixture uses canonical ProtoJSON (no default values), so output must equal input.
    assert_eq!(serde_json::to_value(&scenario).unwrap(), input);
    assert_eq!(
        Scenario::decode(scenario.encode_to_vec().as_slice()).unwrap(),
        scenario
    );
}

#[test]
fn morpho_scenario_round_trips_through_protojson_and_binary() {
    let input: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/morpho_scenario.json")).unwrap();
    let scenario: Scenario = serde_json::from_value(input.clone()).unwrap();
    assert_eq!(scenario.morpho_markets.len(), 2);
    assert_eq!(serde_json::to_value(&scenario).unwrap(), input);
    assert_eq!(
        Scenario::decode(scenario.encode_to_vec().as_slice()).unwrap(),
        scenario
    );
}

#[test]
fn unknown_fields_are_rejected() {
    let err = serde_json::from_str::<Scenario>(r#"{"horizonMs":"1","typo":1}"#);
    assert!(err.is_err());
}
