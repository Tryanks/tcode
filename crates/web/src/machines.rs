use std::cell::RefCell;
use std::rc::Rc;

use serde::de::DeserializeOwned;
use tcode_client::host::FileFailure;
use tcode_client::page::{OwnMachines, PageCall};
use tcode_client::pairing::{HostsChange, PairedHost};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::host::{js_error, window};

struct State {
    told: OwnMachines,
    asked: Vec<(u64, HostsChange)>,
    next: u64,
    watchers: Vec<async_channel::Sender<()>>,
}

#[derive(Clone)]
pub(crate) struct Machines {
    token: Rc<str>,
    state: Rc<RefCell<State>>,
}

impl Machines {
    pub(crate) async fn fetch(token: String) -> Result<Option<Self>, String> {
        let Some(told) = request(&token, None).await? else {
            return Ok(None);
        };
        Ok(Some(Self {
            token: token.into(),
            state: Rc::new(RefCell::new(State {
                told,
                asked: Vec::new(),
                next: 0,
                watchers: Vec::new(),
            })),
        }))
    }

    pub(crate) fn token(&self) -> String {
        self.token.to_string()
    }

    pub(crate) fn told<R>(&self, read: impl FnOnce(&OwnMachines) -> R) -> R {
        read(&self.state.borrow().told)
    }

    pub(crate) fn hear(&self, told: OwnMachines) {
        let changed = self.state.borrow().told != told;
        if changed {
            self.state.borrow_mut().told = told;
            self.announce();
        }
    }

    pub(crate) fn watch(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::bounded(1);
        self.state.borrow_mut().watchers.push(sender);
        receiver
    }

    fn announce(&self) {
        self.state.borrow_mut().watchers.retain(|watcher| {
            let _ = watcher.try_send(());
            !watcher.is_closed()
        });
    }

    pub(crate) fn hosts(&self) -> Result<Vec<PairedHost>, FileFailure> {
        let state = self.state.borrow();
        let mut hosts = state.told.hosts.clone()?;
        for (_, change) in &state.asked {
            change.clone().apply(&mut hosts);
        }
        Ok(hosts)
    }

    pub(crate) fn change(&self, change: HostsChange) -> Result<(), FileFailure> {
        self.hosts()?;
        let id = {
            let mut state = self.state.borrow_mut();
            state.next += 1;
            let id = state.next;
            state.asked.push((id, change.clone()));
            id
        };
        let machines = self.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let call = PageCall::Hosts {
                change: change.clone(),
            };
            let saved: Result<(), String> =
                match machines.call::<Result<(), FileFailure>>(&call).await {
                    Ok(saved) => saved.map_err(|error| error.to_string()),
                    Err(error) => Err(error),
                };
            {
                let mut state = machines.state.borrow_mut();
                state.asked.retain(|(asked, _)| *asked != id);
                if saved.is_ok()
                    && let Ok(hosts) = &mut state.told.hosts
                {
                    change.apply(hosts);
                }
            }
            if let Err(error) = saved {
                log::error!("the machine did not save its machines: {error}");
                machines.announce();
            }
        });
        Ok(())
    }

    pub(crate) async fn call<T: DeserializeOwned>(&self, call: &PageCall) -> Result<T, String> {
        request(&self.token, Some(call))
            .await?
            .ok_or_else(|| "401".into())
    }
}

async fn request<T: DeserializeOwned>(
    token: &str,
    call: Option<&PageCall>,
) -> Result<Option<T>, String> {
    let init = web_sys::RequestInit::new();
    init.set_cache(web_sys::RequestCache::NoStore);
    if let Some(call) = call {
        let body = serde_json::to_string(call).map_err(|error| error.to_string())?;
        init.set_method("POST");
        init.set_body(&JsValue::from_str(&body));
    }
    let request = web_sys::Request::new_with_str_and_init("/machines", &init).map_err(js_error)?;
    let headers = request.headers();
    headers
        .set("Authorization", &format!("Bearer {token}"))
        .map_err(js_error)?;
    let response: web_sys::Response = JsFuture::from(window().fetch_with_request(&request))
        .await
        .map_err(js_error)?
        .dyn_into()
        .map_err(js_error)?;
    if response.status() == 401 {
        return Ok(None);
    }
    let text = JsFuture::from(response.text().map_err(js_error)?)
        .await
        .map_err(js_error)?
        .as_string()
        .unwrap_or_default();
    if !response.ok() {
        return Err(format!("{} {text}", response.status()));
    }
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|error| error.to_string())
}
