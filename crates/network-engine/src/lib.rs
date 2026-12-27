//! Network engine: Windows Filtering Platform (WFP) control for the service
//! (ARCHITECTURE §3.4 and §6, OPTIMIZATION_SAFETY §2.3, ADR-027).
//!
//! [`wfp::Engine`] is the only way to touch WFP from this product. It can
//! change and remove only objects that carry the product's provider key,
//! and every filter it adds carries that key. Nothing here can change or
//! delete another program's filters, so a bug cannot take down Windows
//! Firewall or a third-party product's rules. Another program's filters at
//! the connect layers are only read, to report one that can override this
//! product's block (GO-047).

pub mod session;
pub mod wfp;

#[cfg(test)]
mod testing;
