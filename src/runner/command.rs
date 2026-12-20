// SPDX-License-Identifier: MIT
//! Command runner trait and shared handles.

use std::sync::Arc;

use crate::ServiceError;

/// Runs a local helper command and returns its stdout.
pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, ServiceError>;
}

impl<F> CommandRunner for F
where
    F: Fn(&str, &[&str]) -> Result<String, ServiceError> + Send + Sync,
{
    fn run(&self, program: &str, args: &[&str]) -> Result<String, ServiceError> {
        self(program, args)
    }
}

/// Cloneable shared runner handle.
#[derive(Clone)]
pub struct SharedRunner(pub Arc<dyn CommandRunner>);

impl SharedRunner {
    pub fn new(runner: impl CommandRunner + 'static) -> Self {
        Self(Arc::new(runner))
    }

    pub fn process() -> Self {
        Self(Arc::new(crate::runner::ProcessRunner::new()))
    }

    pub fn run(&self, program: &str, args: &[&str]) -> Result<String, ServiceError> {
        self.0.run(program, args)
    }
}

/// Helper for building a shared runner from a closure.
pub fn closure_runner<F>(f: F) -> SharedRunner
where
    F: Fn(&str, &[&str]) -> Result<String, ServiceError> + Send + Sync + 'static,
{
    SharedRunner(Arc::new(f))
}
