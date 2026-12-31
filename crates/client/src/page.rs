use serde::{Deserialize, Serialize};
use tcode_protocol::UpdateRequest;

use crate::ConnectionState;
use crate::host::{FileFailure, LocalGroup};
use crate::pairing::{HostsChange, PairInvite, PairedHost};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnMachines {
    pub id: Option<String>,
    pub name: Option<String>,
    pub groups: Vec<LocalGroup>,
    pub hosts: Result<Vec<PairedHost>, FileFailure>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum PageCall {
    Pair {
        invite: PairInvite,
        address: Option<std::net::IpAddr>,
    },
    Update {
        host: Box<PairedHost>,
        request: UpdateRequest,
    },
    Hosts {
        change: HostsChange,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageEvent {
    Machines(OwnMachines),
    Link {
        state: ConnectionState,
        host: Option<Box<PairedHost>>,
    },
    Waiting,
}

#[derive(Serialize, Deserialize)]
pub struct PageLine {
    pub page: PageEvent,
}

impl PageLine {
    pub fn read(line: &str) -> Option<PageEvent> {
        if !line.starts_with(r#"{"page":"#) {
            return None;
        }
        Some(serde_json::from_str::<Self>(line).ok()?.page)
    }
}
