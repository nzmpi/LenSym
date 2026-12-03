//! The generated `Event` must encode exactly like the hand-written prost derive it replaced,
//! so stored event logs, their hashes and ClickHouse rows stay valid.

use lensym_sim::{
    CapitalArrival, Event, Heartbeat, Kind, LiquidationAttempt, OracleArrival, PriceStep,
    SendCapital, TakeSnapshot, Withdraw,
};
use prost::Message;

/// The pre-proto `lensym_sim::Event`, verbatim apart from names.
mod old {
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Event {
        #[prost(oneof = "Kind", tags = "1, 2, 3, 4, 5, 6, 7, 8")]
        pub kind: Option<Kind>,
    }
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        PriceStep(PriceStep),
        #[prost(message, tag = "2")]
        Heartbeat(Heartbeat),
        #[prost(message, tag = "3")]
        OracleArrival(OracleArrival),
        #[prost(message, tag = "4")]
        Withdraw(Withdraw),
        #[prost(message, tag = "5")]
        LiquidationAttempt(LiquidationAttempt),
        #[prost(message, tag = "6")]
        SendCapital(SendCapital),
        #[prost(message, tag = "7")]
        CapitalArrival(CapitalArrival),
        #[prost(message, tag = "8")]
        TakeSnapshot(TakeSnapshot),
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct PriceStep {
        #[prost(uint32, tag = "1")]
        pub asset: u32,
        #[prost(uint64, tag = "2")]
        pub seed: u64,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Heartbeat {
        #[prost(uint32, tag = "1")]
        pub asset: u32,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct OracleArrival {
        #[prost(uint32, tag = "1")]
        pub asset: u32,
        #[prost(uint64, tag = "2")]
        pub seq: u64,
        #[prost(uint64, tag = "3")]
        pub published_at: u64,
        #[prost(bytes = "vec", tag = "4")]
        pub price: Vec<u8>,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Withdraw {
        #[prost(uint32, tag = "1")]
        pub index: u32,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct LiquidationAttempt {
        #[prost(uint32, tag = "1")]
        pub liquidator: u32,
        #[prost(uint32, tag = "2")]
        pub borrower: u32,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct SendCapital {
        #[prost(uint32, tag = "1")]
        pub liquidator: u32,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct CapitalArrival {
        #[prost(uint32, tag = "1")]
        pub liquidator: u32,
    }
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct TakeSnapshot {}
}

#[test]
fn every_kind_encodes_like_the_old_derive() {
    let price: Vec<u8> = (1..=32).collect();
    // Each variant twice: with default (omitted) fields and with large non-zero ones.
    let pairs = [0u64, u64::MAX].into_iter().flat_map(|v| {
        let (w, d) = (v as u32, v);
        let p = if v == 0 { Vec::new() } else { price.clone() };
        [
            (
                Kind::PriceStep(PriceStep { asset: w, seed: d }),
                old::Kind::PriceStep(old::PriceStep { asset: w, seed: d }),
            ),
            (
                Kind::Heartbeat(Heartbeat { asset: w }),
                old::Kind::Heartbeat(old::Heartbeat { asset: w }),
            ),
            (
                Kind::OracleArrival(OracleArrival {
                    asset: w,
                    seq: d,
                    published_at: d,
                    price: p.clone(),
                }),
                old::Kind::OracleArrival(old::OracleArrival {
                    asset: w,
                    seq: d,
                    published_at: d,
                    price: p,
                }),
            ),
            (
                Kind::Withdraw(Withdraw { index: w }),
                old::Kind::Withdraw(old::Withdraw { index: w }),
            ),
            (
                Kind::LiquidationAttempt(LiquidationAttempt {
                    liquidator: w,
                    borrower: w,
                }),
                old::Kind::LiquidationAttempt(old::LiquidationAttempt {
                    liquidator: w,
                    borrower: w,
                }),
            ),
            (
                Kind::SendCapital(SendCapital { liquidator: w }),
                old::Kind::SendCapital(old::SendCapital { liquidator: w }),
            ),
            (
                Kind::CapitalArrival(CapitalArrival { liquidator: w }),
                old::Kind::CapitalArrival(old::CapitalArrival { liquidator: w }),
            ),
            (
                Kind::TakeSnapshot(TakeSnapshot {}),
                old::Kind::TakeSnapshot(old::TakeSnapshot {}),
            ),
        ]
    });
    for (new, old) in pairs {
        let new = Event { kind: Some(new) };
        let bytes = old::Event { kind: Some(old) }.encode_to_vec();
        assert_eq!(new.encode_to_vec(), bytes, "{new:?}");
        assert_eq!(Event::decode(bytes.as_slice()).unwrap(), new);
    }
    assert!(Event::default().encode_to_vec().is_empty());
}
