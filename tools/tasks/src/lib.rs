//! Complete task lifecycle: TOML persistence, scheduling, and agent tools.
//!
//! The crate provides task definitions and a registry for creating, listing,
//! updating, and removing persisted tasks. It also owns scheduling and the
//! runtime tool adapters that expose task operations to agents.
//!
//! Agent execution and authorization remain in `agent-runtime`; this crate
//! owns task lifecycle and scheduling behavior.

mod registry;
mod scheduler;
mod tool;

use std::path::PathBuf;

use agent_config::ConfigError;
use agent_runtime::ToolRegistry;

pub use registry::{NewTask, Task, TaskError, TaskRegistry};
pub use scheduler::TaskScheduler;

pub fn register_tools(registry: &mut ToolRegistry, tasks: TaskRegistry) -> Result<(), ConfigError> {
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    registry.register_from_file(data.join("task_list.toml"), tool::TaskList(tasks.clone()))?;
    registry.register_from_file(data.join("task_add.toml"), tool::TaskAdd(tasks.clone()))?;
    registry.register_from_file(data.join("task_remove.toml"), tool::TaskRemove(tasks))
}
