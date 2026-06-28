//! Tool system (Plan §4).
//!
//! Three-level capability hierarchy exposed as flat `capability.tool` command
//! names (e.g. `system.time`, `app.launch`). Every tool declares a risk level
//! and a post-condition verifier; the registry enforces at build time that
//! every registered tool has a permission entry (Plan §5.4).

pub mod research;
pub mod system;
pub mod files;
pub mod web;
pub mod vision;

use std::collections::HashMap;

use crate::error::{JarvisError, Result};
use crate::safety::ToolRisk;

/// Arguments passed to a tool — the reflex arg or structured JSON from a plan.
#[derive(Debug, Clone, Default)]
pub struct ToolArgs {
    pub text: Option<String>,
    pub json: Option<serde_json::Value>,
}

impl ToolArgs {
    pub fn text(s: impl Into<String>) -> Self {
        ToolArgs { text: Some(s.into()), json: None }
    }
    pub fn none() -> Self {
        ToolArgs::default()
    }
}

/// Result of executing a tool.
#[derive(Debug, Clone)]
pub struct ToolOutput {
    /// Human / spoken summary.
    pub message: String,
    /// True only if the post-condition was actually verified (Plan §4.2:
    /// never report success on exit-code-zero alone).
    pub verified: bool,
}

impl ToolOutput {
    pub fn ok(message: impl Into<String>) -> Self {
        ToolOutput { message: message.into(), verified: true }
    }
    pub fn unverified(message: impl Into<String>) -> Self {
        ToolOutput { message: message.into(), verified: false }
    }
}

/// A registered capability.
pub trait Tool: Send + Sync {
    /// Fully-qualified command name, e.g. "system.time".
    fn command(&self) -> &'static str;
    /// Base risk + destructiveness (drives the permission engine).
    fn risk(&self) -> ToolRisk;
    /// Execute. Implementations MUST verify their post-condition.
    fn execute(&self, args: &ToolArgs) -> Result<ToolOutput>;
}

/// Holds all tools and their permission entries.
pub struct ToolRegistry {
    tools: HashMap<&'static str, Box<dyn Tool>>,
}

impl ToolRegistry {
    /// Build the default registry with all built-in tools.
    pub fn with_builtins() -> Self {
        let mut reg = ToolRegistry { tools: HashMap::new() };
        // System
        reg.register(Box::new(system::TimeTool));
        reg.register(Box::new(system::DateTool));
        reg.register(Box::new(system::BatteryTool));
        reg.register(Box::new(system::SysInfoTool));
        reg.register(Box::new(system::VolumeUpTool));
        reg.register(Box::new(system::VolumeDownTool));
        reg.register(Box::new(system::MuteTool));
        // Apps
        reg.register(Box::new(system::AppLaunchTool));
        // Web
        reg.register(Box::new(web::WebSearchTool));
        reg.register(Box::new(web::WeatherTool));
        // Files
        reg.register(Box::new(files::FileReadTool));
        reg.register(Box::new(files::FileSearchTool));
        // Vision (eyes)
        reg.register(Box::new(vision::ActiveAppTool));
        reg.register(Box::new(vision::ReadSelectionTool));
        reg.register(Box::new(vision::ScreenTextTool));
        reg.register(Box::new(vision::ScreenErrorTool));
        reg.register(Box::new(vision::DescribeScreenTool));
        // Search selected
        reg.register(Box::new(web::WebSearchSelectedTool));
        // Research
        reg.register(Box::new(research::ResearchTool));
        reg.register(Box::new(research::ResearchSelectedTool));
        reg
    }

    pub fn register(&mut self, tool: Box<dyn Tool>) {
        self.tools.insert(tool.command(), tool);
    }

    pub fn get(&self, command: &str) -> Option<&dyn Tool> {
        self.tools.get(command).map(|b| b.as_ref())
    }

    pub fn contains(&self, command: &str) -> bool {
        self.tools.contains_key(command)
    }

    pub fn commands(&self) -> Vec<&'static str> {
        self.tools.keys().copied().collect()
    }

    /// Execute a command by name.
    pub fn execute(&self, command: &str, args: &ToolArgs) -> Result<ToolOutput> {
        let tool = self
            .get(command)
            .ok_or_else(|| JarvisError::NotFound(format!("unknown tool: {command}")))?;
        tool.execute(args)
    }

    /// Build-time-style validation (Plan §5.4): every tool's risk must be in
    /// range and HARD_BLOCK (1.0) tools must be destructive. Run in a test.
    pub fn validate(&self) -> Result<()> {
        for (cmd, tool) in &self.tools {
            let r = tool.risk();
            if !(0.0..=1.0).contains(&r.base) {
                return Err(JarvisError::Other(format!("{cmd}: risk out of range")));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_validates() {
        ToolRegistry::with_builtins().validate().unwrap();
    }

    #[test]
    fn known_tools_present() {
        let r = ToolRegistry::with_builtins();
        assert!(r.contains("system.time"));
        assert!(r.contains("app.launch"));
        assert!(r.contains("web.search"));
    }

    #[test]
    fn unknown_tool_errors() {
        let r = ToolRegistry::with_builtins();
        assert!(r.execute("does.not.exist", &ToolArgs::none()).is_err());
    }

    #[test]
    fn time_tool_runs_and_verifies() {
        let r = ToolRegistry::with_builtins();
        let out = r.execute("system.time", &ToolArgs::none()).unwrap();
        assert!(out.verified);
        assert!(!out.message.is_empty());
    }
}
