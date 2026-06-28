use super::{Tool, ToolArgs, ToolOutput};
use crate::error::{JarvisError, Result};
use crate::research;
use crate::research::intent::{ResearchDepth, ResearchTrigger};
use crate::safety::ToolRisk;

pub struct ResearchTool;

impl Tool for ResearchTool {
    fn command(&self) -> &'static str {
        "research.run"
    }
    fn risk(&self) -> ToolRisk {
        ToolRisk { base: 0.2, destructive: false }
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        let raw = a
            .text
            .as_deref()
            .ok_or_else(|| JarvisError::InvalidInput("What should I research, sir?".into()))?;

        let (topic, depth, trigger, source_text) = parse_research_input(raw);

        let result = research::run_research(&topic, trigger, source_text, depth)
            .map_err(|e| JarvisError::Other(format!("research failed: {e}")))?;

        Ok(ToolOutput::ok(result.spoken_summary()))
    }
}

// Additional research-related tools for vision contexts
pub struct ResearchSelectedTool;

impl Tool for ResearchSelectedTool {
    fn command(&self) -> &'static str {
        "research.run_selected"
    }
    fn risk(&self) -> ToolRisk {
        ToolRisk { base: 0.3, destructive: false }
    }
    fn execute(&self, args: &ToolArgs) -> Result<ToolOutput> {
        let text = args
            .text
            .as_deref()
            .ok_or_else(|| JarvisError::InvalidInput("No text selected for research".into()))?;

        // Trigger research on the provided text
        research::run_research(
            text,
            ResearchTrigger::SelectedText,
            Some(text.to_string()),
            ResearchDepth::Standard,
        )
        .map(|result| ToolOutput::ok(result.spoken_summary()))
        .map_err(|e| JarvisError::Other(format!("research failed: {e}")))
    }
}

fn parse_research_input(raw: &str) -> (String, ResearchDepth, ResearchTrigger, Option<String>) {
    let trimmed = raw.trim();

    let is_selection_ref = matches!(trimmed, "this" | "that" | "it")
        || matches!(
            trimmed,
            "on it" | "on this" | "on that"
                | "about this" | "about that" | "about it"
                | "on web" | "on the web"
                | "it on web" | "this on web" | "that on web"
        );

    let depth = if trimmed.contains("deep dive") || trimmed.contains("everything about") {
        ResearchDepth::Deep
    } else if trimmed.contains("quick") || trimmed.contains("brief") {
        ResearchDepth::Quick
    } else {
        ResearchDepth::Standard
    };

    // Strip intent markers to extract actual topic
    let topic = trimmed
        .trim_start_matches("deep dive into")
        .trim_start_matches("deep dive on")
        .trim_start_matches("deep dive")
        .trim_start_matches("everything about")
        .trim_start_matches("research about")
        .trim_start_matches("research on")
        .trim_start_matches("research")
        .trim_start_matches("tell me more about")
        .trim_start_matches("tell me about")
        .trim_start_matches("find out more about")
        .trim_start_matches("give me a deep dive on")
        .trim();

    if is_selection_ref || topic.is_empty() {
        // Research selected text
        (String::new(), depth, ResearchTrigger::SelectedText, None)
    } else {
        (topic.to_string(), depth, ResearchTrigger::Voice, None)
    }
}
