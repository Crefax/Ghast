//! Runs small parts of a client jar's code: the methods that build the tables of entity models and
//! animations. Those tables exist nowhere but in the client's code, and may not be copied into this
//! repository; so they are made where the jar is, on the user's machine, by the jar itself.

pub mod class;
pub mod natives;
pub mod run;
#[cfg(test)]
mod tests;
