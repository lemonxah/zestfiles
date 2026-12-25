use crate::secrets::{SecretService, Vault};
use std::fmt;
use std::path::{Path, PathBuf};
use zestfiles_core::network::{self, Attempt, Credentials, Host, Reach};
use zestfiles_core::{Control, Result};

pub trait Outside: Send + Sync + fmt::Debug {
    fn is_remote(&self, path: &Path) -> bool {
        network::is_remote(path)
    }

    fn server(&self, path: &Path) -> Option<PathBuf> {
        Reach::now().root(path)
    }

    fn near(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut paths = paths;
        paths.retain(|path| !self.is_remote(path));
        paths
    }

    fn visit(&self, _path: &Path) {}

    fn is_connected(&self, _uri: &str) -> bool {
        false
    }

    fn attempt(
        &self,
        _uri: &str,
        _credentials: Option<&Credentials>,
        _accept_host: bool,
        _control: &Control,
    ) -> Option<Result<Attempt>> {
        None
    }

    fn shares(
        &self,
        _uri: &str,
        _credentials: Option<&Credentials>,
        _control: &Control,
    ) -> Option<Result<Vec<Host>>> {
        None
    }

    fn vault(&self) -> Option<&dyn Vault> {
        None
    }
}

#[derive(Debug, Default)]
pub struct System {
    vault: SecretService,
}

impl Outside for System {
    fn near(&self, mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let reach = Reach::now();
        paths.retain(|path| !reach.is_far(path));
        paths
    }

    fn is_connected(&self, uri: &str) -> bool {
        network::is_connected(uri)
    }

    fn attempt(
        &self,
        uri: &str,
        credentials: Option<&Credentials>,
        accept_host: bool,
        control: &Control,
    ) -> Option<Result<Attempt>> {
        Some(network::attempt(uri, credentials, accept_host, control))
    }

    fn shares(
        &self,
        uri: &str,
        credentials: Option<&Credentials>,
        control: &Control,
    ) -> Option<Result<Vec<Host>>> {
        Some(network::server_shares(uri, credentials, control))
    }

    fn vault(&self) -> Option<&dyn Vault> {
        Some(&self.vault)
    }
}

#[derive(Debug)]
pub struct Alone;

impl Outside for Alone {}
