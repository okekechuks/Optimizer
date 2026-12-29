//! The WFP engine session and the product's own objects (GO-040, ADR-027).
//!
//! One [`Engine`] is one dynamic WFP session. Windows removes everything a
//! dynamic session added when its handle closes, including when the owning
//! process crashes, so no filter of this product can outlive the service.
//!
//! Ownership is enforced here, not left to callers:
//! - The provider and sublayer have fixed keys of this product.
//! - Every filter added through [`Engine::add_filter`] carries the provider
//!   key, and a filter with no conditions (which would match all traffic)
//!   is refused.
//! - Listing asks Windows for this provider's filters only, and each answer
//!   is checked again against the provider key.
//! - Deleting reads the filter first, inside a transaction, and refuses one
//!   that is not this product's.
//! - [`contenders`] reads other programs' rules at the two connect layers,
//!   to report one that can override this product's block (GO-047). It
//!   changes and removes nothing.
//!
//! No function takes a raw handle or an arbitrary key to enumerate or delete.

use std::collections::HashSet;
use std::ffi::c_void;
use std::fmt;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr;

use windows::Win32::Foundation::{
    FWP_E_ALREADY_EXISTS, FWP_E_FILTER_NOT_FOUND, FWP_E_PROVIDER_NOT_FOUND,
    FWP_E_SUBLAYER_NOT_FOUND, HANDLE,
};
use windows::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FWP_ACTION_BLOCK, FWP_ACTION_CALLOUT_TERMINATING, FWP_ACTION_CALLOUT_UNKNOWN,
    FWP_ACTION_PERMIT, FWP_ACTION_TYPE, FWP_BYTE_BLOB, FWP_BYTE_BLOB_TYPE,
    FWP_CONDITION_FLAG_IS_LOOPBACK, FWP_FILTER_ENUM_OVERLAPPING, FWP_MATCH_EQUAL,
    FWP_MATCH_FLAGS_NONE_SET, FWP_UINT16, FWP_UINT32, FWPM_ACTION0, FWPM_CONDITION_ALE_APP_ID,
    FWPM_CONDITION_FLAGS, FWPM_CONDITION_IP_REMOTE_PORT, FWPM_DISPLAY_DATA0,
    FWPM_FILTER_CONDITION0, FWPM_FILTER_ENUM_TEMPLATE0, FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT,
    FWPM_FILTER_FLAGS, FWPM_FILTER0, FWPM_LAYER_ALE_AUTH_CONNECT_V4,
    FWPM_LAYER_ALE_AUTH_CONNECT_V6, FWPM_PROVIDER0, FWPM_SESSION_FLAG_DYNAMIC, FWPM_SESSION0,
    FWPM_SUBLAYER0, FwpmEngineClose0, FwpmEngineOpen0, FwpmFilterAdd0, FwpmFilterCreateEnumHandle0,
    FwpmFilterDeleteByKey0, FwpmFilterDestroyEnumHandle0, FwpmFilterEnum0, FwpmFilterGetByKey0,
    FwpmFreeMemory0, FwpmGetAppIdFromFileName0, FwpmProviderAdd0, FwpmProviderGetByKey0,
    FwpmSubLayerAdd0, FwpmSubLayerGetByKey0, FwpmTransactionAbort0, FwpmTransactionBegin0,
    FwpmTransactionCommit0,
};
use windows::Win32::Storage::FileSystem::{GetFinalPathNameByHandleW, VOLUME_NAME_NT};
use windows::Win32::System::Com::CoCreateGuid;
use windows::Win32::System::Rpc::RPC_C_AUTHN_DEFAULT;
use windows::core::{GUID, PCWSTR, PWSTR};

/// The product's WFP provider. Fixed, so every object this product adds can
/// be told from every other program's.
pub const PROVIDER_KEY: GUID = GUID::from_u128(0xdf0f60c3_8020_416f_b0ca_b963f1ae932e);
/// The product's sublayer, owned by [`PROVIDER_KEY`].
pub const SUBLAYER_KEY: GUID = GUID::from_u128(0x2caf73f8_b7aa_4f4e_afd2_caf528a879ad);

const DISPLAY_NAME: &str = "Game Optimizer";
const PROVIDER_DESCRIPTION: &str = "Temporary network rules made during an optimisation session";
const SUBLAYER_DESCRIPTION: &str = "Game Optimizer session rules";
/// The sublayer's priority among all sublayers. Deliberately in the middle
/// of the range: this product's rules neither override a security product's
/// nor are overridden by every other rule. Tested against Windows Firewall
/// and third-party products in GO-047.
const SUBLAYER_WEIGHT: u16 = 0x2000;
/// How long this session waits to begin a transaction while another session
/// holds one, instead of Windows' default of 15 s. The wait ends in an error,
/// so a stuck transaction elsewhere cannot hang the service.
const TRANSACTION_TIMEOUT_MS: u32 = 5_000;
/// Filters read per call when listing.
const BATCH: u32 = 100;

const ERROR_ACCESS_DENIED: u32 = 5;
/// The Base Filtering Engine service is not running.
const RPC_S_SERVER_UNAVAILABLE: u32 = 1722;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WfpError {
    /// Windows refused or failed a call.
    Call { call: &'static str, code: u32 },
    /// Another engine session of this product holds the provider. Only one
    /// may at a time.
    AlreadyRegistered,
    /// No filter has that key.
    NotFound,
    /// A filter has that key, but it is not this product's. It was left
    /// alone.
    NotProductOwned,
    /// A filter must say which traffic it matches. One with no conditions
    /// would match everything.
    NoConditions,
    /// A program named by its native path must be named by a whole path in
    /// Windows' native form, `\Device\...`.
    NotANativePath,
    /// A set of filters was committed but not all of them could be read
    /// back. The rest of the set was removed.
    NotVerified,
}

impl WfpError {
    /// The Base Filtering Engine is not running (ARCHITECTURE §6: the
    /// caller must not claim rules are active).
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Self::Call { code, .. } if *code == RPC_S_SERVER_UNAVAILABLE)
    }

    /// The caller is not an administrator.
    pub fn is_access_denied(&self) -> bool {
        matches!(self, Self::Call { code, .. } if *code == ERROR_ACCESS_DENIED)
    }
}

impl fmt::Display for WfpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Call { call, code } => write!(f, "{call} failed with code {code:#010x}"),
            Self::AlreadyRegistered => {
                f.write_str("another network session of this product is already open")
            }
            Self::NotFound => f.write_str("no such network rule"),
            Self::NotProductOwned => f.write_str("that network rule is not this product's"),
            Self::NoConditions => f.write_str("a network rule needs at least one condition"),
            Self::NotANativePath => {
                f.write_str(r"a program must be named by its whole native path, \Device\...")
            }
            Self::NotVerified => f.write_str(
                "network rules were applied but could not be confirmed, so they were removed",
            ),
        }
    }
}

impl std::error::Error for WfpError {}

fn check(call: &'static str, code: u32) -> Result<(), WfpError> {
    if code == 0 {
        Ok(())
    } else {
        Err(WfpError::Call { call, code })
    }
}

/// An HRESULT as the unsigned code the WFP functions return.
fn code_of(hresult: windows::core::HRESULT) -> u32 {
    hresult.0 as u32
}

/// Where a filter applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// An application connecting out over IPv4.
    ConnectV4,
    /// An application connecting out over IPv6.
    ConnectV6,
}

impl Layer {
    /// Every layer a filter of this product can be added to. Listing walks
    /// these, so a layer added to the enum is listed without further work.
    const ALL: [Self; 2] = [Self::ConnectV4, Self::ConnectV6];

    fn key(self) -> GUID {
        match self {
            Self::ConnectV4 => FWPM_LAYER_ALE_AUTH_CONNECT_V4,
            Self::ConnectV6 => FWPM_LAYER_ALE_AUTH_CONNECT_V6,
        }
    }

    fn from_key(key: &GUID) -> Option<Self> {
        Self::ALL.into_iter().find(|layer| layer.key() == *key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Permit,
    Block,
}

impl Action {
    fn kind(self) -> FWP_ACTION_TYPE {
        match self {
            Self::Permit => FWP_ACTION_PERMIT,
            Self::Block => FWP_ACTION_BLOCK,
        }
    }

    fn from_kind(kind: FWP_ACTION_TYPE) -> Option<Self> {
        [Self::Permit, Self::Block]
            .into_iter()
            .find(|action| action.kind() == kind)
    }
}

/// What a filter matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition<'a> {
    RemotePort(u16),
    /// The connection leaves this PC: it is not to a loopback address or
    /// one of this PC's own. A block with it leaves a program's connections
    /// to its own helpers alone (GO-044).
    NotLoopback,
    /// Connections made by this program file (GO-043). Windows turns the
    /// path into the file's device path (its app ID), so the same file
    /// matches however it was started, and a copy of it elsewhere does not.
    /// The file must exist when the filter is added.
    App(&'a Path),
    /// Connections made by the program file at this native path
    /// (`\Device\HarddiskVolume3\...`), the form the process list gives
    /// (GO-044). The app ID is built from the path itself: Windows' app ID is
    /// that path in lowercase. No file is opened, so a program can be named
    /// while it runs from a folder the service cannot read, and a path that
    /// names no file matches nothing.
    NativeApp(&'a str),
}

/// A filter to add. All of its conditions must match.
#[derive(Clone, Copy, Debug)]
pub struct FilterSpec<'a> {
    pub name: &'a str,
    pub layer: Layer,
    pub action: Action,
    pub conditions: &'a [Condition<'a>],
}

/// A filter of this product, as Windows lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedFilter {
    pub key: GUID,
    /// Windows' run-time id, for diagnostics.
    pub id: u64,
    pub name: String,
    pub layer: Option<Layer>,
    pub action: Option<Action>,
}

/// Which of the product's registration objects exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registration {
    pub provider: bool,
    pub sublayer: bool,
}

/// What of this product exists in WFP right now, whichever session made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inventory {
    pub registration: Registration,
    pub filters: Vec<OwnedFilter>,
}

impl Inventory {
    /// Nothing of this product is left.
    pub fn is_empty(&self) -> bool {
        !self.registration.provider && !self.registration.sublayer && self.filters.is_empty()
    }
}

/// Lists the product's objects without registering or changing anything:
/// for diagnostics, and to check that a closed session left nothing behind.
/// Needs no session of the product, so it works while another holds the
/// provider.
pub fn inventory() -> Result<Inventory, WfpError> {
    // Not dynamic and not registered: this session adds nothing.
    let engine = Engine::connect(0)?;
    let registration = engine.registration()?;
    // A filter needs its provider to exist, so without one there are none,
    // and Windows would not list by a provider that is not there.
    let filters = if registration.provider {
        engine.owned_filters()?
    } else {
        Vec::new()
    };
    Ok(Inventory {
        registration,
        filters,
    })
}

/// One dynamic WFP session with the product's provider and sublayer.
///
/// Dropping it closes the session, and Windows removes everything it added.
pub struct Engine {
    handle: HANDLE,
}

// SAFETY: a WFP engine handle may be used from any thread. It is not `Sync`:
// a transaction belongs to the handle, so two threads using one handle
// could end up inside each other's transaction.
unsafe impl Send for Engine {}

impl Engine {
    /// Opens a dynamic session and registers the provider and sublayer.
    ///
    /// Fails with [`WfpError::AlreadyRegistered`] if another session of this
    /// product holds them, and with an error whose
    /// [`is_unavailable`](WfpError::is_unavailable) is true if the Base
    /// Filtering Engine is not running.
    pub fn open() -> Result<Self, WfpError> {
        // From here, dropping closes the session on any failure.
        let engine = Self::connect(FWPM_SESSION_FLAG_DYNAMIC)?;
        engine.register()?;
        Ok(engine)
    }

    /// Opens a session without registering anything.
    fn connect(flags: u32) -> Result<Self, WfpError> {
        let mut name = wide(DISPLAY_NAME);
        let session = FWPM_SESSION0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                description: PWSTR::null(),
            },
            flags,
            txnWaitTimeoutInMSec: TRANSACTION_TIMEOUT_MS,
            ..Default::default()
        };
        let mut handle = HANDLE::default();
        // SAFETY: `session` and `name` outlive the call, and `handle` is a
        // valid out-parameter.
        let code = unsafe {
            FwpmEngineOpen0(
                PCWSTR::null(),
                RPC_C_AUTHN_DEFAULT as u32,
                None,
                Some(&session),
                &mut handle,
            )
        };
        check("FwpmEngineOpen0", code)?;
        Ok(Self { handle })
    }

    /// Adds the provider and sublayer in one transaction, so a failure
    /// leaves neither.
    fn register(&self) -> Result<(), WfpError> {
        let transaction = Transaction::begin(self.handle)?;
        let mut provider_name = wide(DISPLAY_NAME);
        let mut provider_description = wide(PROVIDER_DESCRIPTION);
        let provider = FWPM_PROVIDER0 {
            providerKey: PROVIDER_KEY,
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(provider_name.as_mut_ptr()),
                description: PWSTR(provider_description.as_mut_ptr()),
            },
            // Not persistent: the session is dynamic.
            flags: 0,
            ..Default::default()
        };
        // SAFETY: the structures and the strings they point to outlive the
        // calls.
        let code = unsafe { FwpmProviderAdd0(self.handle, &provider, None) };
        if code == code_of(FWP_E_ALREADY_EXISTS) {
            return Err(WfpError::AlreadyRegistered);
        }
        check("FwpmProviderAdd0", code)?;

        let mut sublayer_name = wide(DISPLAY_NAME);
        let mut sublayer_description = wide(SUBLAYER_DESCRIPTION);
        let mut provider_key = PROVIDER_KEY;
        let sublayer = FWPM_SUBLAYER0 {
            subLayerKey: SUBLAYER_KEY,
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(sublayer_name.as_mut_ptr()),
                description: PWSTR(sublayer_description.as_mut_ptr()),
            },
            flags: 0,
            providerKey: &mut provider_key,
            weight: SUBLAYER_WEIGHT,
            ..Default::default()
        };
        // SAFETY: as above.
        check("FwpmSubLayerAdd0", unsafe {
            FwpmSubLayerAdd0(self.handle, &sublayer, None)
        })?;
        transaction.commit()
    }

    /// Whether the product's provider and sublayer exist in this session.
    pub fn registration(&self) -> Result<Registration, WfpError> {
        let mut provider: *mut FWPM_PROVIDER0 = ptr::null_mut();
        // SAFETY: valid key and out-pointer; the result is freed below.
        let code = unsafe { FwpmProviderGetByKey0(self.handle, &PROVIDER_KEY, &mut provider) };
        let provider_found = found("FwpmProviderGetByKey0", code, FWP_E_PROVIDER_NOT_FOUND)?;
        if provider_found {
            free(provider);
        }
        let mut sublayer: *mut FWPM_SUBLAYER0 = ptr::null_mut();
        // SAFETY: as above.
        let code = unsafe { FwpmSubLayerGetByKey0(self.handle, &SUBLAYER_KEY, &mut sublayer) };
        let sublayer_found = found("FwpmSubLayerGetByKey0", code, FWP_E_SUBLAYER_NOT_FOUND)?;
        if sublayer_found {
            free(sublayer);
        }
        Ok(Registration {
            provider: provider_found,
            sublayer: sublayer_found,
        })
    }

    /// Adds a filter that belongs to this product. Returns its key.
    pub fn add_filter(&mut self, spec: &FilterSpec<'_>) -> Result<GUID, WfpError> {
        let keys = self.add_filters(std::slice::from_ref(spec))?;
        Ok(keys[0])
    }

    /// Adds filters that belong to this product in one transaction: all of
    /// them or none (GO-042). Then reads them back, and if any is missing,
    /// removes the rest of the set and fails, so a partial set never stays
    /// active. Returns the keys in the order of `specs`.
    pub fn add_filters(&mut self, specs: &[FilterSpec<'_>]) -> Result<Vec<GUID>, WfpError> {
        let keys = specs.iter().map(|_| new_key()).collect::<Result<_, _>>()?;
        self.add_filters_keyed(specs, keys)
    }

    fn add_filters_keyed(
        &mut self,
        specs: &[FilterSpec<'_>],
        keys: Vec<GUID>,
    ) -> Result<Vec<GUID>, WfpError> {
        // Every filter is checked and built before anything is added, so a
        // filter that would match everything, or a program path Windows
        // cannot resolve, stops the set with nothing added.
        let mut prepared = specs.iter().map(prepare).collect::<Result<Vec<_>, _>>()?;
        if specs.is_empty() {
            return Ok(keys);
        }
        let transaction = Transaction::begin(self.handle)?;
        for (filter, key) in prepared.iter_mut().zip(&keys) {
            add_prepared(self.handle, Some(PROVIDER_KEY), SUBLAYER_KEY, *key, filter)?;
        }
        transaction.commit()?;

        let listed = self.owned_filters();
        verify_set(keys, listed, |keys| self.delete_filters(keys))
    }

    /// The filters of this product, and no others.
    pub fn owned_filters(&self) -> Result<Vec<OwnedFilter>, WfpError> {
        owned_filters(self.handle)
    }

    /// Removes one filter of this product. Another program's filter is left
    /// alone and reported as [`WfpError::NotProductOwned`].
    pub fn delete_filter(&mut self, key: GUID) -> Result<(), WfpError> {
        self.delete_filters(&[key])
    }

    /// Removes filters of this product in one transaction: all of them or
    /// none. If any key is unknown ([`WfpError::NotFound`]) or not this
    /// product's ([`WfpError::NotProductOwned`]), nothing is removed. A key
    /// listed twice is removed once.
    pub fn delete_filters(&mut self, keys: &[GUID]) -> Result<(), WfpError> {
        let mut seen = HashSet::new();
        let keys: Vec<GUID> = keys
            .iter()
            .copied()
            .filter(|key| seen.insert(key.to_u128()))
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        // The transaction holds the filter database still between the
        // ownership checks and the deletes.
        let transaction = Transaction::begin(self.handle)?;
        // Every key is checked before any is deleted.
        for key in &keys {
            let mut filter: *mut FWPM_FILTER0 = ptr::null_mut();
            // SAFETY: valid key and out-pointer; the result is freed below.
            let code = unsafe { FwpmFilterGetByKey0(self.handle, key, &mut filter) };
            if !found("FwpmFilterGetByKey0", code, FWP_E_FILTER_NOT_FOUND)? {
                return Err(WfpError::NotFound);
            }
            // SAFETY: Windows returned a filter, valid until freed.
            let ours = unsafe { is_ours(&*filter) };
            free(filter);
            if !ours {
                return Err(WfpError::NotProductOwned);
            }
        }
        for key in &keys {
            // SAFETY: valid key, checked above.
            check("FwpmFilterDeleteByKey0", unsafe {
                FwpmFilterDeleteByKey0(self.handle, key)
            })?;
        }
        transaction.commit()
    }

    /// Removes every filter of this product in one transaction: all or
    /// none. Returns how many. Nothing else is touched, and the provider and
    /// sublayer stay until the session closes.
    pub fn remove_all_filters(&mut self) -> Result<usize, WfpError> {
        let transaction = Transaction::begin(self.handle)?;
        let filters = owned_filters(self.handle)?;
        for filter in &filters {
            // SAFETY: the key came from this product's own listing.
            check("FwpmFilterDeleteByKey0", unsafe {
                FwpmFilterDeleteByKey0(self.handle, &filter.key)
            })?;
        }
        transaction.commit()?;
        Ok(filters.len())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `open` and is closed once. Windows
        // removes the session's objects.
        let _ = unsafe { FwpmEngineClose0(self.handle) };
    }
}

/// A WFP transaction, aborted unless committed.
struct Transaction {
    handle: HANDLE,
    open: bool,
}

impl Transaction {
    fn begin(handle: HANDLE) -> Result<Self, WfpError> {
        // SAFETY: a valid engine handle.
        check("FwpmTransactionBegin0", unsafe {
            FwpmTransactionBegin0(handle, 0)
        })?;
        Ok(Self { handle, open: true })
    }

    fn commit(mut self) -> Result<(), WfpError> {
        self.open = false;
        // SAFETY: a transaction is open on this handle.
        let code = unsafe { FwpmTransactionCommit0(self.handle) };
        if code != 0 {
            // SAFETY: as above.
            let _ = unsafe { FwpmTransactionAbort0(self.handle) };
        }
        check("FwpmTransactionCommit0", code)
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        if self.open {
            // SAFETY: a transaction is open on this handle.
            let _ = unsafe { FwpmTransactionAbort0(self.handle) };
        }
    }
}

/// An open filter enumeration, closed on drop.
struct FilterEnum {
    engine: HANDLE,
    handle: HANDLE,
}

impl Drop for FilterEnum {
    fn drop(&mut self) {
        // SAFETY: created by `FwpmFilterCreateEnumHandle0` on this engine.
        let _ = unsafe { FwpmFilterDestroyEnumHandle0(self.engine, self.handle) };
    }
}

fn owned_filters(engine: HANDLE) -> Result<Vec<OwnedFilter>, WfpError> {
    let mut found = Vec::new();
    // Windows has no all-layers listing: an empty layer key is refused.
    for layer in Layer::ALL {
        owned_filters_in(engine, layer, &mut found)?;
    }
    Ok(found)
}

fn owned_filters_in(
    engine: HANDLE,
    layer: Layer,
    found: &mut Vec<OwnedFilter>,
) -> Result<(), WfpError> {
    let mut provider = PROVIDER_KEY;
    let template = FWPM_FILTER_ENUM_TEMPLATE0 {
        providerKey: &mut provider,
        layerKey: layer.key(),
        enumType: FWP_FILTER_ENUM_OVERLAPPING,
        // Without a mask no filter matches.
        actionMask: u32::MAX,
        ..Default::default()
    };
    let mut handle = HANDLE::default();
    // SAFETY: the template and the key it points to outlive the call.
    check("FwpmFilterCreateEnumHandle0", unsafe {
        FwpmFilterCreateEnumHandle0(engine, Some(&template), &mut handle)
    })?;
    let enumeration = FilterEnum { engine, handle };

    loop {
        let mut entries: *mut *mut FWPM_FILTER0 = ptr::null_mut();
        let mut returned = 0u32;
        // SAFETY: valid handles and out-pointers; `entries` is freed below.
        check("FwpmFilterEnum0", unsafe {
            FwpmFilterEnum0(
                engine,
                enumeration.handle,
                BATCH,
                &mut entries,
                &mut returned,
            )
        })?;
        for index in 0..returned as usize {
            // SAFETY: Windows returned `returned` valid filter pointers.
            let filter = unsafe { &**entries.add(index) };
            // The template is a request, not a guarantee.
            // SAFETY: the provider key pointer is null or valid.
            if !unsafe { is_ours(filter) } {
                continue;
            }
            found.push(OwnedFilter {
                key: filter.filterKey,
                id: filter.filterId,
                name: read_name(filter.displayData.name),
                layer: Layer::from_key(&filter.layerKey),
                action: Action::from_kind(filter.action.r#type),
            });
        }
        if !entries.is_null() {
            free(entries);
        }
        if returned < BATCH {
            return Ok(());
        }
    }
}

/// How another program's rule can let through a connection this product's
/// block refuses (GO-047).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContenderKind {
    /// A Permit that lower sublayers may not override, as
    /// `FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT` makes it. A Block in this
    /// product's sublayer does not stop the connections it matches.
    HardPermit,
    /// A callout that decides at run time. It may return a hard Permit, or
    /// may never; its rule does not say.
    Callout,
}

/// Another program's rule that Windows weighs before this product's and
/// that can let through a connection this product blocks. Read only: it is
/// never changed or removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contender {
    /// The name of the program's WFP provider, if the rule has one.
    pub provider: Option<String>,
    pub name: String,
    pub layer: Layer,
    pub kind: ContenderKind,
    /// The programs the rule names, as their app IDs (lower-case native
    /// paths). Empty if it names none, so it may match any program.
    pub apps: Vec<String>,
}

/// Whether a rule of another program can override this product's Block.
/// Sublayers are weighed from the highest weight down, and a Block in a
/// lower one stops anything but a hard Permit. Rules in a sublayer of the
/// same weight are counted, as Windows does not say which comes first.
fn contender_kind(
    sublayer_weight: u16,
    action: FWP_ACTION_TYPE,
    flags: FWPM_FILTER_FLAGS,
) -> Option<ContenderKind> {
    if sublayer_weight < SUBLAYER_WEIGHT {
        return None;
    }
    if action == FWP_ACTION_PERMIT && flags.0 & FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT.0 != 0 {
        Some(ContenderKind::HardPermit)
    } else if action == FWP_ACTION_CALLOUT_TERMINATING || action == FWP_ACTION_CALLOUT_UNKNOWN {
        Some(ContenderKind::Callout)
    } else {
        None
    }
}

/// Every rule of another program that can override this product's blocks
/// (GO-047). Reads only: nothing is registered, changed or removed, so it
/// works with or without a session of this product. Needs administrator
/// rights, as all WFP listing does.
pub fn contenders() -> Result<Vec<Contender>, WfpError> {
    let engine = Engine::connect(0)?;
    let mut weights = std::collections::HashMap::new();
    let mut providers = std::collections::HashMap::new();
    let mut found = Vec::new();
    for layer in Layer::ALL {
        contenders_in(
            engine.handle,
            layer,
            &mut weights,
            &mut providers,
            &mut found,
        )?;
    }
    Ok(found)
}

fn contenders_in(
    engine: HANDLE,
    layer: Layer,
    weights: &mut std::collections::HashMap<u128, Option<u16>>,
    providers: &mut std::collections::HashMap<u128, Option<String>>,
    found: &mut Vec<Contender>,
) -> Result<(), WfpError> {
    // No provider and no conditions: every filter at the layer.
    let template = FWPM_FILTER_ENUM_TEMPLATE0 {
        layerKey: layer.key(),
        enumType: FWP_FILTER_ENUM_OVERLAPPING,
        actionMask: u32::MAX,
        ..Default::default()
    };
    let mut handle = HANDLE::default();
    // SAFETY: the template outlives the call.
    check("FwpmFilterCreateEnumHandle0", unsafe {
        FwpmFilterCreateEnumHandle0(engine, Some(&template), &mut handle)
    })?;
    let enumeration = FilterEnum { engine, handle };

    loop {
        let mut entries: *mut *mut FWPM_FILTER0 = ptr::null_mut();
        let mut returned = 0u32;
        // SAFETY: valid handles and out-pointers; `entries` is freed below.
        check("FwpmFilterEnum0", unsafe {
            FwpmFilterEnum0(
                engine,
                enumeration.handle,
                BATCH,
                &mut entries,
                &mut returned,
            )
        })?;
        for index in 0..returned as usize {
            // SAFETY: Windows returned `returned` valid filter pointers.
            let filter = unsafe { &**entries.add(index) };
            // SAFETY: the provider key pointer is null or valid.
            if unsafe { is_ours(filter) } {
                continue;
            }
            let weight = *weights
                .entry(filter.subLayerKey.to_u128())
                .or_insert_with(|| sublayer_weight(engine, &filter.subLayerKey));
            // A sublayer that cannot be read is counted: better a warning
            // too many than a conflict missed.
            let weight = weight.unwrap_or(u16::MAX);
            let Some(kind) = contender_kind(weight, filter.action.r#type, filter.flags) else {
                continue;
            };
            let provider = if filter.providerKey.is_null() {
                None
            } else {
                // SAFETY: not null, and valid while the entries live.
                let key = unsafe { *filter.providerKey };
                providers
                    .entry(key.to_u128())
                    .or_insert_with(|| provider_name(engine, &key))
                    .clone()
            };
            found.push(Contender {
                provider,
                name: read_name(filter.displayData.name),
                layer,
                kind,
                // SAFETY: the filter is valid while the entries live.
                apps: unsafe { app_ids_in(filter) },
            });
        }
        if !entries.is_null() {
            free(entries);
        }
        if returned < BATCH {
            return Ok(());
        }
    }
}

/// A sublayer's weight, or `None` if it cannot be read.
fn sublayer_weight(engine: HANDLE, key: &GUID) -> Option<u16> {
    let mut sublayer: *mut FWPM_SUBLAYER0 = ptr::null_mut();
    // SAFETY: valid key and out-pointer; the result is freed below.
    let code = unsafe { FwpmSubLayerGetByKey0(engine, key, &mut sublayer) };
    if code != 0 || sublayer.is_null() {
        return None;
    }
    // SAFETY: Windows returned a sublayer, valid until freed.
    let weight = unsafe { (*sublayer).weight };
    free(sublayer);
    Some(weight)
}

/// A provider's display name, or `None` if it cannot be read.
fn provider_name(engine: HANDLE, key: &GUID) -> Option<String> {
    let mut provider: *mut FWPM_PROVIDER0 = ptr::null_mut();
    // SAFETY: valid key and out-pointer; the result is freed below.
    let code = unsafe { FwpmProviderGetByKey0(engine, key, &mut provider) };
    if code != 0 || provider.is_null() {
        return None;
    }
    // SAFETY: Windows returned a provider, valid until freed.
    let name = read_name(unsafe { (*provider).displayData.name });
    free(provider);
    Some(name).filter(|n| !n.is_empty())
}

/// The app IDs a filter's conditions name, as lower-case paths.
///
/// # Safety
/// `filter` must be as Windows returned it: its condition array and the
/// blobs it points to valid.
unsafe fn app_ids_in(filter: &FWPM_FILTER0) -> Vec<String> {
    if filter.filterCondition.is_null() {
        return Vec::new();
    }
    // SAFETY: the caller guarantees the array and its length.
    let conditions = unsafe {
        std::slice::from_raw_parts(filter.filterCondition, filter.numFilterConditions as usize)
    };
    conditions
        .iter()
        .filter(|c| {
            c.fieldKey == FWPM_CONDITION_ALE_APP_ID
                && c.matchType == FWP_MATCH_EQUAL
                && c.conditionValue.r#type == FWP_BYTE_BLOB_TYPE
        })
        .filter_map(|c| {
            // SAFETY: the type says the union holds a blob pointer.
            let blob = unsafe { c.conditionValue.Anonymous.byteBlob };
            if blob.is_null() {
                return None;
            }
            // SAFETY: Windows returned the blob with its size.
            let bytes = unsafe { std::slice::from_raw_parts((*blob).data, (*blob).size as usize) };
            let wide: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .take_while(|&unit| unit != 0)
                .collect();
            Some(String::from_utf16_lossy(&wide).to_lowercase())
        })
        .collect()
}

/// Verifies a committed set against what Windows lists
/// (OPTIMIZATION_SAFETY §2.3). A failed read-back is a failed set: the caller
/// gets no keys, so the set must not stay active and `remove` takes it out.
/// If even that fails, closing the session still removes it.
fn verify_set(
    keys: Vec<GUID>,
    listed: Result<Vec<OwnedFilter>, WfpError>,
    remove: impl FnOnce(&[GUID]) -> Result<(), WfpError>,
) -> Result<Vec<GUID>, WfpError> {
    let listed: HashSet<u128> = match listed {
        Ok(listed) => listed.iter().map(|f| f.key.to_u128()).collect(),
        Err(e) => {
            let _ = remove(&keys);
            return Err(e);
        }
    };
    let present: Vec<GUID> = keys
        .iter()
        .copied()
        .filter(|key| listed.contains(&key.to_u128()))
        .collect();
    if present.len() != keys.len() {
        // Only the listed ones: a removal naming a missing key removes none.
        let _ = remove(&present);
        return Err(WfpError::NotVerified);
    }
    Ok(keys)
}

/// Whether a filter carries this product's provider key.
///
/// # Safety
/// `filter.providerKey` must be null or valid, as it is in anything Windows
/// returned.
unsafe fn is_ours(filter: &FWPM_FILTER0) -> bool {
    // SAFETY: the caller guarantees the pointer.
    !filter.providerKey.is_null() && unsafe { *filter.providerKey } == PROVIDER_KEY
}

/// A program's app ID, as Windows built it. Freed on drop.
struct AppId(*mut FWP_BYTE_BLOB);

impl AppId {
    fn of(path: &Path) -> Result<Self, WfpError> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut blob: *mut FWP_BYTE_BLOB = ptr::null_mut();
        // SAFETY: a null-terminated path and a valid out-pointer.
        check("FwpmGetAppIdFromFileName0", unsafe {
            FwpmGetAppIdFromFileName0(PCWSTR(wide.as_ptr()), &mut blob)
        })?;
        Ok(Self(blob))
    }
}

impl Drop for AppId {
    fn drop(&mut self) {
        if !self.0.is_null() {
            free(self.0);
        }
    }
}

/// `image` with any short 8.3 names given in full. The process list keeps the
/// short names a program was started with, but Windows names the program by
/// the long ones when it matches rules. The path is left as it is when the
/// file cannot be opened.
fn long_names(image: &str) -> String {
    // Every short name Windows makes has a tilde.
    if !image.contains('~') {
        return image.to_owned();
    }
    // No access to the file's content is asked for.
    let opened = std::fs::OpenOptions::new()
        .access_mode(0)
        .open(format!(r"\\?\GLOBALROOT{image}"));
    let Ok(file) = opened else {
        return image.to_owned();
    };
    let mut full = vec![0u16; 32_768];
    // SAFETY: an open file handle, and a buffer passed with its length.
    // By default the names are the normalized, long ones.
    let len = unsafe {
        GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut full, VOLUME_NAME_NT)
    } as usize;
    if len == 0 || len >= full.len() {
        return image.to_owned();
    }
    String::from_utf16_lossy(&full[..len])
}

/// An app ID built from a native image path: the path, with long names, in
/// lowercase as UTF-16 with its terminating null.
struct NativeAppId {
    /// The bytes the blob points to. A heap buffer, so it does not move.
    #[cfg_attr(not(test), allow(dead_code))]
    data: Vec<u16>,
    blob: Box<FWP_BYTE_BLOB>,
}

impl NativeAppId {
    fn of(image: &str) -> Result<Self, WfpError> {
        let image = image.trim();
        let lower = image.to_lowercase();
        // A whole native path names a device and a file below it.
        if !lower.starts_with(r"\device\") || lower.ends_with('\\') || lower.contains('\0') {
            return Err(WfpError::NotANativePath);
        }
        let full = long_names(image).to_lowercase();
        let mut data: Vec<u16> = full.encode_utf16().chain(Some(0)).collect();
        let blob = Box::new(FWP_BYTE_BLOB {
            size: (data.len() * 2) as u32,
            data: data.as_mut_ptr().cast(),
        });
        Ok(Self { data, blob })
    }

    #[cfg(test)]
    fn bytes(&self) -> Vec<u8> {
        self.data.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
}

/// A filter in Windows' form, built before any transaction begins.
struct Prepared {
    name: Vec<u16>,
    layer: GUID,
    action: FWP_ACTION_TYPE,
    /// Always empty in the product; a test sets one to stand in for
    /// another program's rule.
    flags: FWPM_FILTER_FLAGS,
    conditions: Vec<FWPM_FILTER_CONDITION0>,
    /// The app IDs the conditions point to, kept alive with them.
    _app_ids: Vec<AppId>,
    _native_ids: Vec<NativeAppId>,
}

/// Checks a filter and builds its Windows form. Refuses one with no
/// conditions, which would match all traffic.
fn prepare(spec: &FilterSpec<'_>) -> Result<Prepared, WfpError> {
    if spec.conditions.is_empty() {
        return Err(WfpError::NoConditions);
    }
    let mut app_ids = Vec::new();
    let mut native_ids = Vec::new();
    let mut conditions = Vec::with_capacity(spec.conditions.len());
    for condition in spec.conditions {
        let mut c = FWPM_FILTER_CONDITION0 {
            matchType: FWP_MATCH_EQUAL,
            ..Default::default()
        };
        match *condition {
            Condition::RemotePort(port) => {
                c.fieldKey = FWPM_CONDITION_IP_REMOTE_PORT;
                c.conditionValue.r#type = FWP_UINT16;
                c.conditionValue.Anonymous.uint16 = port;
            }
            Condition::NotLoopback => {
                c.fieldKey = FWPM_CONDITION_FLAGS;
                c.matchType = FWP_MATCH_FLAGS_NONE_SET;
                c.conditionValue.r#type = FWP_UINT32;
                c.conditionValue.Anonymous.uint32 = FWP_CONDITION_FLAG_IS_LOOPBACK;
            }
            Condition::App(path) => {
                let app = AppId::of(path)?;
                c.fieldKey = FWPM_CONDITION_ALE_APP_ID;
                c.conditionValue.r#type = FWP_BYTE_BLOB_TYPE;
                // Windows' allocation does not move when `app` does.
                c.conditionValue.Anonymous.byteBlob = app.0;
                app_ids.push(app);
            }
            Condition::NativeApp(image) => {
                let mut app = NativeAppId::of(image)?;
                c.fieldKey = FWPM_CONDITION_ALE_APP_ID;
                c.conditionValue.r#type = FWP_BYTE_BLOB_TYPE;
                // The box does not move when `app` does.
                c.conditionValue.Anonymous.byteBlob = &mut *app.blob;
                native_ids.push(app);
            }
        }
        conditions.push(c);
    }
    Ok(Prepared {
        name: wide(spec.name),
        layer: spec.layer.key(),
        action: spec.action.kind(),
        flags: FWPM_FILTER_FLAGS(0),
        conditions,
        _app_ids: app_ids,
        _native_ids: native_ids,
    })
}

/// Adds a prepared filter under `provider` in `sublayer`. Every filter of
/// this product comes through [`Engine::add_filters`], which passes the
/// product's provider. Tests also use it for another program's filter.
fn add_prepared(
    engine: HANDLE,
    provider: Option<GUID>,
    sublayer: GUID,
    key: GUID,
    prepared: &mut Prepared,
) -> Result<(), WfpError> {
    let mut provider = provider;
    let filter = FWPM_FILTER0 {
        filterKey: key,
        displayData: FWPM_DISPLAY_DATA0 {
            name: PWSTR(prepared.name.as_mut_ptr()),
            description: PWSTR::null(),
        },
        providerKey: provider
            .as_mut()
            .map_or(ptr::null_mut(), |p| p as *mut GUID),
        layerKey: prepared.layer,
        subLayerKey: sublayer,
        // The weight is left empty: Windows assigns one.
        numFilterConditions: prepared.conditions.len() as u32,
        filterCondition: prepared.conditions.as_mut_ptr(),
        action: FWPM_ACTION0 {
            r#type: prepared.action,
            ..Default::default()
        },
        flags: prepared.flags,
        ..Default::default()
    };
    // SAFETY: the filter and everything it points to outlive the call.
    check("FwpmFilterAdd0", unsafe {
        FwpmFilterAdd0(engine, &filter, None, None)
    })
}

/// Reads a get-by-key answer: `Ok(true)` if found, `Ok(false)` if Windows
/// says the object does not exist, an error otherwise.
fn found(
    call: &'static str,
    code: u32,
    not_found: windows::core::HRESULT,
) -> Result<bool, WfpError> {
    if code == 0 {
        Ok(true)
    } else if code == code_of(not_found) {
        Ok(false)
    } else {
        Err(WfpError::Call { call, code })
    }
}

/// Frees memory Windows allocated for an answer.
fn free<T>(memory: *mut T) {
    let mut p = memory.cast::<c_void>();
    // SAFETY: `memory` came from a WFP call that allocates with
    // `FwpmFreeMemory0`, and is freed once.
    unsafe { FwpmFreeMemory0(&mut p) };
}

fn new_key() -> Result<GUID, WfpError> {
    // SAFETY: no preconditions.
    unsafe { CoCreateGuid() }.map_err(|e| WfpError::Call {
        call: "CoCreateGuid",
        code: e.code().0 as u32,
    })
}

/// A null-terminated UTF-16 copy for a Windows call.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn read_name(name: PWSTR) -> String {
    if name.is_null() {
        String::new()
    } else {
        // SAFETY: Windows returns null-terminated strings.
        unsafe { name.to_string() }.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::start;
    use windows::Win32::NetworkManagement::WindowsFilteringPlatform::FWPM_SUBLAYER_UNIVERSAL;

    fn open() -> Engine {
        Engine::open().expect("the Base Filtering Engine should answer")
    }

    fn spec<'a>(name: &'a str, conditions: &'a [Condition<'a>]) -> FilterSpec<'a> {
        FilterSpec {
            name,
            layer: Layer::ConnectV4,
            // Permit: a test filter must never block anything.
            action: Action::Permit,
            conditions,
        }
    }

    /// A filter owned by no provider, as another program's would be.
    fn add_foreign(engine: &Engine) -> GUID {
        let key = new_key().unwrap();
        let conditions = [Condition::RemotePort(9)];
        let mut filter = prepare(&spec(
            "Game Optimizer test: another program's filter",
            &conditions,
        ))
        .unwrap();
        add_prepared(
            engine.handle,
            None,
            FWPM_SUBLAYER_UNIVERSAL,
            key,
            &mut filter,
        )
        .expect("adding a foreign filter");
        key
    }

    #[test]
    fn only_a_hard_permit_or_a_callout_weighed_first_can_override_a_block() {
        let hard = FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT;
        let none = FWPM_FILTER_FLAGS(0);
        let above = SUBLAYER_WEIGHT + 1;
        let below = SUBLAYER_WEIGHT - 1;
        assert_eq!(
            contender_kind(above, FWP_ACTION_PERMIT, hard),
            Some(ContenderKind::HardPermit)
        );
        // Same weight: Windows does not say which sublayer comes first.
        assert_eq!(
            contender_kind(SUBLAYER_WEIGHT, FWP_ACTION_PERMIT, hard),
            Some(ContenderKind::HardPermit)
        );
        // A soft Permit is overridden by the Block.
        assert_eq!(contender_kind(above, FWP_ACTION_PERMIT, none), None);
        // A Block only adds to ours.
        assert_eq!(contender_kind(above, FWP_ACTION_BLOCK, hard), None);
        for callout in [FWP_ACTION_CALLOUT_TERMINATING, FWP_ACTION_CALLOUT_UNKNOWN] {
            assert_eq!(
                contender_kind(above, callout, none),
                Some(ContenderKind::Callout)
            );
            assert_eq!(contender_kind(below, callout, none), None);
        }
        // Weighed after ours, even a hard Permit comes too late.
        assert_eq!(contender_kind(below, FWP_ACTION_PERMIT, hard), None);
    }

    /// A sublayer of no provider in `engine`'s dynamic session, gone when it
    /// closes.
    fn add_test_sublayer(engine: &Engine, weight: u16) -> GUID {
        let key = new_key().unwrap();
        let mut name = super::wide("Game Optimizer test sublayer");
        let sublayer = FWPM_SUBLAYER0 {
            subLayerKey: key,
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                description: PWSTR::null(),
            },
            weight,
            ..Default::default()
        };
        // SAFETY: the sublayer and its name outlive the call.
        check("FwpmSubLayerAdd0", unsafe {
            FwpmSubLayerAdd0(engine.handle, &sublayer, None)
        })
        .unwrap();
        key
    }

    #[test]
    fn another_programs_hard_permit_weighed_first_is_reported() {
        use std::io::Write;
        let Some(_one) = start() else { return };
        let engine = open();
        let above = add_test_sublayer(&engine, SUBLAYER_WEIGHT + 0x1000);
        let below = add_test_sublayer(&engine, SUBLAYER_WEIGHT - 0x1000);
        // A program on a volume that does not exist, so the rules match no
        // real connection, and only on one port.
        let program = r"\Device\HarddiskVolume99\go-test\Contender.exe";
        let conditions = [Condition::NativeApp(program), Condition::RemotePort(9)];
        for (name, sublayer, flags) in [
            ("Game Optimizer test contender: hard, first", above, true),
            ("Game Optimizer test contender: soft, first", above, false),
            ("Game Optimizer test contender: hard, after", below, true),
        ] {
            let mut filter = prepare(&spec(name, &conditions)).unwrap();
            if flags {
                filter.flags = FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT;
            }
            add_prepared(
                engine.handle,
                None,
                sublayer,
                new_key().unwrap(),
                &mut filter,
            )
            .expect("adding a test contender");
        }

        let found = contenders().unwrap();
        let (tests, others): (Vec<_>, Vec<_>) = found
            .iter()
            .partition(|c| c.name.starts_with("Game Optimizer test contender"));
        assert_eq!(
            tests,
            [&Contender {
                provider: None,
                name: "Game Optimizer test contender: hard, first".to_owned(),
                layer: Layer::ConnectV4,
                kind: ContenderKind::HardPermit,
                apps: vec![program.to_lowercase()],
            }]
        );
        // What this PC has, for the record. Not `eprintln!`, which the test
        // harness hides.
        let mut err = std::io::stderr();
        let _ = writeln!(
            err,
            "other programs' rules that can override: {}",
            others.len()
        );
        for c in others {
            let _ = writeln!(
                err,
                "  {:?} {:?} {:?} {:?} apps {}",
                c.layer,
                c.kind,
                c.provider,
                c.name,
                c.apps.len()
            );
        }
    }

    fn exists(engine: &Engine, key: GUID) -> bool {
        let mut filter: *mut FWPM_FILTER0 = ptr::null_mut();
        // SAFETY: valid key and out-pointer.
        let code = unsafe { FwpmFilterGetByKey0(engine.handle, &key, &mut filter) };
        let present = found("FwpmFilterGetByKey0", code, FWP_E_FILTER_NOT_FOUND).unwrap();
        if present {
            free(filter);
        }
        present
    }

    #[test]
    fn errors_are_told_apart() {
        let call = |code| WfpError::Call { call: "x", code };
        assert!(call(ERROR_ACCESS_DENIED).is_access_denied());
        assert!(call(RPC_S_SERVER_UNAVAILABLE).is_unavailable());
        assert!(!call(RPC_S_SERVER_UNAVAILABLE).is_access_denied());
        assert!(!WfpError::NotFound.is_unavailable());
        assert!(WfpError::NotProductOwned.to_string().contains("not this"));
    }

    #[test]
    fn keys_and_layers_round_trip() {
        for layer in [Layer::ConnectV4, Layer::ConnectV6] {
            assert_eq!(Layer::from_key(&layer.key()), Some(layer));
        }
        for action in [Action::Permit, Action::Block] {
            assert_eq!(Action::from_kind(action.kind()), Some(action));
        }
        assert_eq!(Layer::from_key(&GUID::zeroed()), None);
        assert_ne!(PROVIDER_KEY, SUBLAYER_KEY);
    }

    #[test]
    fn only_a_filter_with_the_products_provider_key_is_ours() {
        // In the product's sublayer, which alone must not make it ours.
        let mut filter = FWPM_FILTER0 {
            subLayerKey: SUBLAYER_KEY,
            ..Default::default()
        };
        // SAFETY (all three calls): the provider key pointer is null or
        // points at a GUID that is alive.
        assert!(!unsafe { is_ours(&filter) }, "no provider");
        let mut other = GUID::from_u128(PROVIDER_KEY.to_u128() ^ 1);
        filter.providerKey = &mut other;
        assert!(!unsafe { is_ours(&filter) }, "another provider");
        let mut ours = PROVIDER_KEY;
        filter.providerKey = &mut ours;
        assert!(unsafe { is_ours(&filter) });
    }

    /// `keys` as a listing gives them.
    fn listing(keys: &[GUID]) -> Vec<OwnedFilter> {
        keys.iter()
            .map(|&key| OwnedFilter {
                key,
                id: 0,
                name: String::new(),
                layer: None,
                action: None,
            })
            .collect()
    }

    #[test]
    fn a_set_with_a_filter_missing_is_removed_and_refused() {
        let keys: Vec<GUID> = (1..=3).map(GUID::from_u128).collect();
        let there = [keys[0], keys[2]];
        let mut removed = Vec::new();
        let result = verify_set(keys.clone(), Ok(listing(&there)), |asked| {
            removed.push(asked.to_vec());
            Ok(())
        });
        assert_eq!(result, Err(WfpError::NotVerified));
        assert_eq!(removed, [there.to_vec()]);
        // A removal that fails does not change the answer.
        assert_eq!(
            verify_set(keys, Ok(listing(&there)), |_| Err(WfpError::NotFound)),
            Err(WfpError::NotVerified)
        );
    }

    #[test]
    fn a_set_is_kept_only_when_it_can_be_read_back() {
        let keys: Vec<GUID> = (1..=2).map(GUID::from_u128).collect();
        // The filters of earlier sets are listed too, in any order.
        let all = listing(&[GUID::from_u128(9), keys[1], keys[0]]);
        assert_eq!(
            verify_set(keys.clone(), Ok(all), |_| panic!("nothing to remove")),
            Ok(keys.clone())
        );
        // Nothing can be listed: the whole set goes, and the error is told.
        let unread = WfpError::Call {
            call: "FwpmFilterEnum0",
            code: RPC_S_SERVER_UNAVAILABLE,
        };
        let mut removed = Vec::new();
        let result = verify_set(keys.clone(), Err(unread.clone()), |asked| {
            removed.push(asked.to_vec());
            Ok(())
        });
        assert_eq!(result, Err(unread));
        assert_eq!(removed, [keys]);
    }

    #[test]
    fn a_rule_is_built_for_its_program_and_spares_loopback() {
        let conditions = [
            Condition::NativeApp(r"\Device\HarddiskVolume3\Tools\Helper.exe"),
            Condition::NotLoopback,
        ];
        let app_id: Vec<u8> = r"\device\harddiskvolume3\tools\helper.exe"
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        for (layer, layer_key) in [
            (Layer::ConnectV4, FWPM_LAYER_ALE_AUTH_CONNECT_V4),
            (Layer::ConnectV6, FWPM_LAYER_ALE_AUTH_CONNECT_V6),
        ] {
            let built = prepare(&FilterSpec {
                layer,
                action: Action::Block,
                ..spec("Game Optimizer test", &conditions)
            })
            .unwrap();
            assert_eq!(built.layer, layer_key);
            assert_eq!(built.action, FWP_ACTION_BLOCK);
            let [app, loopback] = built.conditions.as_slice() else {
                panic!("{} conditions", built.conditions.len());
            };

            assert_eq!(app.fieldKey, FWPM_CONDITION_ALE_APP_ID);
            assert_eq!(app.matchType, FWP_MATCH_EQUAL);
            assert_eq!(app.conditionValue.r#type, FWP_BYTE_BLOB_TYPE);
            // SAFETY: the type says the union holds a blob, and `built` keeps
            // it and its bytes alive.
            let named = unsafe {
                let blob = &*app.conditionValue.Anonymous.byteBlob;
                std::slice::from_raw_parts(blob.data, blob.size as usize)
            };
            assert_eq!(named, app_id);

            // None of the flags set, so a loopback connection does not match.
            assert_eq!(loopback.fieldKey, FWPM_CONDITION_FLAGS);
            assert_eq!(loopback.matchType, FWP_MATCH_FLAGS_NONE_SET);
            assert_eq!(loopback.conditionValue.r#type, FWP_UINT32);
            // SAFETY: the type says the union holds a u32.
            let flags = unsafe { loopback.conditionValue.Anonymous.uint32 };
            assert_eq!(flags, FWP_CONDITION_FLAG_IS_LOOPBACK);
        }
    }

    #[test]
    fn a_rule_that_cannot_be_built_is_refused_before_windows_is_asked() {
        // An engine that was never opened, so a set that got as far as a
        // transaction would fail with Windows' own error instead. Never
        // dropped: there is nothing to close.
        let mut engine = std::mem::ManuallyDrop::new(Engine {
            handle: HANDLE::default(),
        });
        let good = [Condition::RemotePort(9)];
        let not_native = [Condition::NativeApp(r"C:\foo.exe")];
        for layer in Layer::ALL {
            // A block with no condition would cut every program off.
            let everything = FilterSpec {
                layer,
                action: Action::Block,
                ..spec("matches everything", &[])
            };
            assert_eq!(engine.add_filter(&everything), Err(WfpError::NoConditions));
            // One such filter refuses the whole set.
            assert_eq!(
                engine.add_filters(&[spec("Game Optimizer test", &good), everything]),
                Err(WfpError::NoConditions)
            );
        }
        assert_eq!(
            engine.add_filters(&[
                spec("Game Optimizer test", &good),
                spec("Game Optimizer test, no native path", &not_native),
            ]),
            Err(WfpError::NotANativePath)
        );
    }

    #[test]
    fn a_filter_with_no_conditions_is_refused() {
        let Some(_one) = start() else { return };
        let mut engine = open();
        assert_eq!(
            engine.add_filter(&spec("matches everything", &[])),
            Err(WfpError::NoConditions)
        );
        assert!(engine.owned_filters().unwrap().is_empty());
    }

    #[test]
    fn opening_registers_the_provider_and_sublayer() {
        let Some(_one) = start() else { return };
        let engine = open();
        assert_eq!(
            engine.registration().unwrap(),
            Registration {
                provider: true,
                sublayer: true
            }
        );
        assert!(engine.owned_filters().unwrap().is_empty());
    }

    #[test]
    fn a_second_session_waits_for_the_first_and_the_first_is_unharmed() {
        let Some(_one) = start() else { return };
        let mut first = open();
        let key = first
            .add_filter(&spec("Game Optimizer test", &[Condition::RemotePort(9)]))
            .unwrap();
        assert_eq!(Engine::open().err(), Some(WfpError::AlreadyRegistered));
        // The refused session did not disturb the first.
        assert_eq!(first.owned_filters().unwrap().len(), 1);
        assert!(exists(&first, key));
        drop(first);
        // Closing the first released the provider.
        let second = open();
        assert!(second.owned_filters().unwrap().is_empty());
    }

    #[test]
    fn closing_the_session_removes_its_filters() {
        let Some(_one) = start() else { return };
        let mut engine = open();
        engine
            .add_filter(&spec("Game Optimizer test", &[Condition::RemotePort(9)]))
            .unwrap();
        drop(engine);
        let engine = open();
        assert!(engine.owned_filters().unwrap().is_empty());
    }

    #[test]
    fn only_the_products_filters_are_listed_and_removed() {
        let Some(_one) = start() else { return };
        let mut engine = open();
        let foreign = add_foreign(&engine);
        let conditions = [Condition::RemotePort(9)];
        let first = engine
            .add_filter(&spec("Game Optimizer test 1", &conditions))
            .unwrap();
        let second = engine
            .add_filter(&spec("Game Optimizer test 2", &conditions))
            .unwrap();

        // Listing shows ours and not the other program's.
        let listed = engine.owned_filters().unwrap();
        let mut keys: Vec<u128> = listed.iter().map(|f| f.key.to_u128()).collect();
        keys.sort_unstable();
        let mut expected = vec![first.to_u128(), second.to_u128()];
        expected.sort_unstable();
        assert_eq!(keys, expected);
        let one = listed.iter().find(|f| f.key == first).unwrap();
        assert_eq!(one.name, "Game Optimizer test 1");
        assert_eq!(one.layer, Some(Layer::ConnectV4));
        assert_eq!(one.action, Some(Action::Permit));

        // Deleting the other program's filter is refused and changes nothing.
        assert_eq!(
            engine.delete_filter(foreign),
            Err(WfpError::NotProductOwned)
        );
        assert!(exists(&engine, foreign));
        // An unknown key is reported, not ignored.
        assert_eq!(
            engine.delete_filter(new_key().unwrap()),
            Err(WfpError::NotFound)
        );

        // Deleting ours works, once.
        engine.delete_filter(first).unwrap();
        assert!(!exists(&engine, first));
        assert_eq!(engine.delete_filter(first), Err(WfpError::NotFound));

        // Removing all takes ours and leaves the other program's.
        assert_eq!(engine.remove_all_filters(), Ok(1));
        assert!(engine.owned_filters().unwrap().is_empty());
        assert!(exists(&engine, foreign));
        assert_eq!(engine.remove_all_filters(), Ok(0));
        // The registration stays until the session closes.
        assert_eq!(
            engine.registration().unwrap(),
            Registration {
                provider: true,
                sublayer: true
            }
        );
    }

    fn owned_keys(engine: &Engine) -> Vec<u128> {
        let mut keys: Vec<u128> = engine
            .owned_filters()
            .unwrap()
            .iter()
            .map(|f| f.key.to_u128())
            .collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn a_set_of_filters_is_added_whole() {
        let Some(_one) = start() else { return };
        let mut engine = open();
        let conditions = [Condition::RemotePort(9)];
        let v6 = FilterSpec {
            layer: Layer::ConnectV6,
            ..spec("Game Optimizer test v6", &conditions)
        };
        let keys = engine
            .add_filters(&[
                spec("Game Optimizer test 1", &conditions),
                spec("Game Optimizer test 2", &conditions),
                v6,
            ])
            .unwrap();
        assert_eq!(keys.len(), 3);
        let mut expected: Vec<u128> = keys.iter().map(|k| k.to_u128()).collect();
        expected.sort_unstable();
        assert_eq!(owned_keys(&engine), expected);
        let listed = engine.owned_filters().unwrap();
        let v6 = listed.iter().find(|f| f.key == keys[2]).unwrap();
        assert_eq!(v6.layer, Some(Layer::ConnectV6));
        // An empty set changes nothing.
        assert_eq!(engine.add_filters(&[]), Ok(Vec::new()));
        assert_eq!(owned_keys(&engine).len(), 3);
    }

    #[test]
    fn a_set_that_fails_part_way_leaves_none_of_it() {
        let Some(_one) = start() else { return };
        let mut engine = open();
        let conditions = [Condition::RemotePort(9)];
        let before = engine
            .add_filter(&spec("Game Optimizer test: already there", &conditions))
            .unwrap();

        // The third add reuses the first key, so Windows refuses it after
        // two were added inside the transaction.
        let (a, b) = (new_key().unwrap(), new_key().unwrap());
        let specs = [
            spec("Game Optimizer test a", &conditions),
            spec("Game Optimizer test b", &conditions),
            spec("Game Optimizer test a again", &conditions),
        ];
        let failed = engine.add_filters_keyed(&specs, vec![a, b, a]);
        assert!(
            matches!(
                failed,
                Err(WfpError::Call {
                    call: "FwpmFilterAdd0",
                    ..
                })
            ),
            "{failed:?}"
        );
        assert!(!exists(&engine, a));
        assert!(!exists(&engine, b));
        // What was there before is untouched.
        assert_eq!(owned_keys(&engine), vec![before.to_u128()]);

        // A filter matching everything is refused before anything is added.
        let refused = engine.add_filters(&[
            spec("Game Optimizer test ok", &conditions),
            spec("matches everything", &[]),
        ]);
        assert_eq!(refused, Err(WfpError::NoConditions));
        assert_eq!(owned_keys(&engine), vec![before.to_u128()]);
    }

    #[test]
    fn a_removal_that_cannot_be_done_whole_removes_nothing() {
        let Some(_one) = start() else { return };
        let mut engine = open();
        let foreign = add_foreign(&engine);
        let conditions = [Condition::RemotePort(9)];
        let keys = engine
            .add_filters(&[
                spec("Game Optimizer test 1", &conditions),
                spec("Game Optimizer test 2", &conditions),
            ])
            .unwrap();
        let (one, two) = (keys[0], keys[1]);

        // Another program's filter in the set: nothing is removed.
        assert_eq!(
            engine.delete_filters(&[one, foreign]),
            Err(WfpError::NotProductOwned)
        );
        // An unknown key in the set: nothing is removed.
        assert_eq!(
            engine.delete_filters(&[one, new_key().unwrap()]),
            Err(WfpError::NotFound)
        );
        assert!(exists(&engine, one) && exists(&engine, two));
        assert!(exists(&engine, foreign));

        // A whole set, with a key listed twice, is removed once.
        engine.delete_filters(&[one, two, one]).unwrap();
        assert!(owned_keys(&engine).is_empty());
        assert!(exists(&engine, foreign));
        assert_eq!(engine.delete_filters(&[]), Ok(()));
    }

    /// Set in the child process of the identity test: the addresses to try.
    const CONNECT_TO: &str = "NETWORK_ENGINE_CONNECT_TO";
    const CONNECT_MARK: &str = "network-engine connect";

    /// Runs only as a child of the tests that need another program: tries
    /// each address and prints the result.
    #[test]
    fn connect_child() {
        let Some(targets) = std::env::var_os(CONNECT_TO) else {
            return;
        };
        for target in targets.to_string_lossy().split(',') {
            let address: std::net::SocketAddr = target.parse().unwrap();
            let result =
                std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(3));
            let outcome = match result {
                Ok(_) => "ok".to_owned(),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => "timed out".to_owned(),
                Err(e) => format!("refused {}", e.raw_os_error().unwrap_or(-1)),
            };
            println!("{CONNECT_MARK} {target} {outcome}");
        }
    }

    /// Runs `program` (a copy of this test binary) as a connect child, and
    /// returns which targets it reached.
    fn reach(program: &Path, targets: &[std::net::SocketAddr]) -> Vec<bool> {
        let list: Vec<String> = targets.iter().map(|t| t.to_string()).collect();
        let output = std::process::Command::new(program)
            .args([
                "--exact",
                "wfp::tests::connect_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CONNECT_TO, list.join(","))
            .output()
            .expect("running the connect child");
        let text = String::from_utf8_lossy(&output.stdout);
        list.iter()
            .map(|target| {
                let line = text
                    .lines()
                    .find(|l| l.contains(&format!("{CONNECT_MARK} {target} ")))
                    .unwrap_or_else(|| panic!("no result for {target}: {text}"));
                line.trim_end().ends_with(" ok")
            })
            .collect()
    }

    /// Connects from this process.
    fn reach_here(targets: &[std::net::SocketAddr]) -> Vec<bool> {
        targets
            .iter()
            .map(|t| {
                std::net::TcpStream::connect_timeout(t, std::time::Duration::from_secs(3)).is_ok()
            })
            .collect()
    }

    /// A folder for the test's program copies, removed afterwards.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        /// An empty folder beside the test binary, so on its volume, as
        /// [`native_path_of`] needs. A CI runner's temporary folder is on
        /// another one. Its path is also likely an 8.3 one, which Windows
        /// keeps in a file's app id: a likely reason a rule there did not
        /// match its program.
        fn new(name: &str) -> Self {
            let exe = std::env::current_exe().unwrap();
            let folder = format!("network-engine-{name}-{}", std::process::id());
            let dir = exe.with_file_name(folder);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_rule_matches_the_program_it_names_and_no_other() {
        let Some(_one) = start() else { return };
        // Two copies of this test binary: one the rule names, one it does
        // not. Same content, different files.
        let scratch = Scratch::new("identity");
        let exe = std::env::current_exe().unwrap();
        let named = scratch.0.join("named-helper.exe");
        let other = scratch.0.join("other-helper.exe");
        std::fs::copy(&exe, &named).unwrap();
        std::fs::copy(&exe, &other).unwrap();

        // Loopback listeners on both IP versions. Connections queue in the
        // backlog, so nothing needs to accept them.
        let v4 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let v6 = std::net::TcpListener::bind("[::1]:0").expect("IPv6 loopback");
        let targets = [v4.local_addr().unwrap(), v6.local_addr().unwrap()];

        // Without rules, everyone connects.
        assert_eq!(reach(&named, &targets), [true, true]);

        // Block the named copy, on the listeners' ports only.
        let mut engine = open();
        let v4_conditions = [
            Condition::App(&named),
            Condition::RemotePort(targets[0].port()),
        ];
        let v6_conditions = [
            Condition::App(&named),
            Condition::RemotePort(targets[1].port()),
        ];
        let keys = engine
            .add_filters(&[
                FilterSpec {
                    name: "Game Optimizer test: block one program, IPv4",
                    layer: Layer::ConnectV4,
                    action: Action::Block,
                    conditions: &v4_conditions,
                },
                FilterSpec {
                    name: "Game Optimizer test: block one program, IPv6",
                    layer: Layer::ConnectV6,
                    action: Action::Block,
                    conditions: &v6_conditions,
                },
            ])
            .unwrap();

        // The named program is blocked on both IP versions.
        assert_eq!(reach(&named, &targets), [false, false]);
        // A copy of the same file elsewhere is not.
        assert_eq!(reach(&other, &targets), [true, true]);
        // Nor is this process.
        assert_eq!(reach_here(&targets), [true, true]);

        // Removing the rules lets the named program through again.
        engine.delete_filters(&keys).unwrap();
        assert_eq!(reach(&named, &targets), [true, true]);
    }

    /// The native path of a process, as the process list gives it.
    fn native_image(process: HANDLE) -> String {
        use windows::Win32::System::Threading::{PROCESS_NAME_NATIVE, QueryFullProcessImageNameW};
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        // SAFETY: the buffer and its length are passed together.
        unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_NATIVE,
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
        }
        .expect("native path");
        String::from_utf16_lossy(&buffer[..len as usize])
    }

    fn own_native_path() -> String {
        // SAFETY: the pseudo handle of this process needs no closing.
        native_image(unsafe { windows::Win32::System::Threading::GetCurrentProcess() })
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    /// The native path of a Win32 path such as `C:\folder\file.exe`, with the
    /// same names, long or short.
    fn native_form(path: &Path) -> String {
        use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
        let text = path.to_str().expect("a printable path");
        let drive: Vec<u16> = text[..2].encode_utf16().chain(Some(0)).collect();
        let mut device = [0u16; 1024];
        // SAFETY: a null-terminated drive name and a buffer of known length.
        let len = unsafe { QueryDosDeviceW(PCWSTR(drive.as_ptr()), Some(&mut device)) };
        assert_ne!(len, 0, "the device of {text}");
        let device: Vec<u16> = device.iter().copied().take_while(|&c| c != 0).collect();
        format!("{}{}", String::from_utf16_lossy(&device), &text[2..])
    }

    /// A copy of this test binary under a folder and a name too long for 8.3,
    /// in the temporary folder, as its long and its short path. `None` where
    /// the volume keeps no short names.
    fn long_and_short(name: &str) -> Option<(Scratch, std::path::PathBuf, std::path::PathBuf)> {
        use windows::Win32::Storage::FileSystem::{GetLongPathNameW, GetShortPathNameW};
        let folder = format!("network-engine short names {name} {}", std::process::id());
        let scratch = Scratch(std::env::temp_dir().join(folder));
        std::fs::create_dir_all(&scratch.0).unwrap();
        let program = scratch.0.join("a-program-with-a-long-name.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let path = |units: &[u16], len: u32| {
            assert!(len != 0 && (len as usize) < units.len(), "a path");
            std::path::PathBuf::from(String::from_utf16_lossy(&units[..len as usize]))
        };
        let mut units = [0u16; 1024];
        // SAFETY: a null-terminated path and a buffer of known length.
        let len = unsafe { GetLongPathNameW(PCWSTR(wide(&program).as_ptr()), Some(&mut units)) };
        let long = path(&units, len);
        // SAFETY: as above.
        let len = unsafe { GetShortPathNameW(PCWSTR(wide(&long).as_ptr()), Some(&mut units)) };
        let short = path(&units, len);
        if !short.to_string_lossy().contains('~') {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "skipped: no 8.3 names on this volume");
            return None;
        }
        Some((scratch, long, short))
    }

    /// What the process list gives for `program` when it is started by that
    /// path.
    fn listed_image_of(program: &Path) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut child = std::process::Command::new(program)
            .args(["--exact", "wfp::tests::hold_child", "--test-threads=1"])
            .env(HOLD_AT, listener.local_addr().unwrap().to_string())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("starting the hold child");
        // It is running once it has connected.
        let _connection = listener.accept().unwrap();
        let image = native_image(HANDLE(child.as_raw_handle()));
        drop(child.stdin.take());
        child.wait().unwrap();
        image
    }

    /// GO-043: short names in a program's path are given in full, as Windows
    /// names the program when it matches rules.
    #[test]
    fn short_names_in_a_native_path_are_given_in_full() {
        let Some((_scratch, long, short)) = long_and_short("expanded") else {
            return;
        };
        let (long, short) = (native_form(&long), native_form(&short));
        assert_ne!(long.to_lowercase(), short.to_lowercase());
        assert_eq!(long_names(&short).to_lowercase(), long.to_lowercase());
        assert_eq!(
            NativeAppId::of(&short).unwrap().data,
            NativeAppId::of(&long).unwrap().data
        );
        // A path that cannot be opened is left as it is.
        let gone = r"\Device\HarddiskVolume999\NOSUCH~1\gone.exe";
        assert_eq!(long_names(gone), gone);
    }

    /// GO-043: a program started by its short path is blocked too.
    #[test]
    fn a_program_started_by_its_short_path_is_blocked() {
        use std::io::Write;
        let Some(_one) = start() else { return };
        let Some((_scratch, long, short)) = long_and_short("blocked") else {
            return;
        };
        let listed = listed_image_of(&short);
        let note = |text: String| {
            let _ = writeln!(std::io::stderr(), "{text}");
        };
        note(format!(
            "the process list keeps the short names: {}",
            listed.contains('~')
        ));
        // TEST-NET-1 (RFC 5737): never routed, so nothing real is reached.
        let targets: [std::net::SocketAddr; 1] = ["192.0.2.1:9".parse().unwrap()];
        assert_ne!(
            outcomes(&short, &targets)[0],
            BLOCKED,
            "nothing blocks it yet"
        );

        let mut engine = open();
        let block = |engine: &mut Engine, conditions: &[Condition<'_>]| {
            engine
                .add_filters(&[FilterSpec {
                    name: "Game Optimizer test: block a short path",
                    layer: Layer::ConnectV4,
                    action: Action::Block,
                    conditions,
                }])
                .unwrap()
        };
        // For the record: the app id Windows builds from the short path.
        let keys = block(
            &mut engine,
            &[Condition::App(&short), Condition::NotLoopback],
        );
        note(format!(
            "a rule with the short names blocks it: {}",
            outcomes(&short, &targets)[0] == BLOCKED
        ));
        engine.delete_filters(&keys).unwrap();

        let keys = block(
            &mut engine,
            &[Condition::NativeApp(&listed), Condition::NotLoopback],
        );
        assert_eq!(outcomes(&short, &targets)[0], BLOCKED);
        assert_eq!(outcomes(&long, &targets)[0], BLOCKED);
        engine.delete_filters(&keys).unwrap();
        assert_ne!(outcomes(&short, &targets)[0], BLOCKED);
    }

    /// The native path of `path`, a file on the same volume as this test
    /// binary.
    fn native_path_of(path: &Path) -> String {
        let exe = std::env::current_exe().unwrap();
        let exe = exe.to_string_lossy();
        let native = own_native_path();
        // `C:\rest` and `\Device\HarddiskVolumeN\rest` end alike.
        let rest = &exe[2..];
        assert!(native.to_lowercase().ends_with(&rest.to_lowercase()));
        let device = &native[..native.len() - rest.len()];
        let path = path.to_string_lossy();
        assert_eq!(
            path[..2].to_lowercase(),
            exe[..2].to_lowercase(),
            "same volume"
        );
        format!("{device}{}", &path[2..])
    }

    #[test]
    fn a_native_app_id_is_what_windows_makes_for_the_file() {
        let ours = NativeAppId::of(&own_native_path()).unwrap();
        let exe = std::env::current_exe().unwrap();
        let windows = match AppId::of(&exe) {
            Ok(id) => id,
            Err(err) if err.is_access_denied() => {
                eprintln!("skipped: {err}");
                return;
            }
            Err(err) => panic!("{err}"),
        };
        // SAFETY: Windows returned a valid blob of `size` bytes.
        let theirs = unsafe {
            let blob = &*windows.0;
            std::slice::from_raw_parts(blob.data, blob.size as usize).to_vec()
        };
        assert_eq!(ours.bytes(), theirs);
        assert_eq!(ours.blob.size as usize, theirs.len());
    }

    #[test]
    fn only_a_whole_native_path_names_a_program() {
        for bad in [
            "",
            "   ",
            r"C:\Program Files\Foo\foo.exe",
            r"\?\C:\foo.exe",
            "foo.exe",
            r"\Device\HarddiskVolume3\Foo\",
            "\\Device\\Harddisk\0Volume3\\foo.exe",
        ] {
            assert!(
                matches!(NativeAppId::of(bad), Err(WfpError::NotANativePath)),
                "{bad:?}"
            );
        }
        let id = NativeAppId::of(r" \Device\HarddiskVolume3\Foo\Bar.EXE ").unwrap();
        let text: Vec<u16> = r"\device\harddiskvolume3\foo\bar.exe"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        assert_eq!(id.data, text);
    }

    #[test]
    fn a_rule_can_name_a_program_by_its_native_path() {
        let Some(_one) = start() else { return };
        let scratch = Scratch::new("native");
        let exe = std::env::current_exe().unwrap();
        let named = scratch.0.join("Native-Named-Helper.exe");
        let other = scratch.0.join("native-other-helper.exe");
        std::fs::copy(&exe, &named).unwrap();
        std::fs::copy(&exe, &other).unwrap();
        // In another case than Windows reports it, as a process list may.
        let native = native_path_of(&named).to_uppercase();

        let v4 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let v6 = std::net::TcpListener::bind("[::1]:0").expect("IPv6 loopback");
        let targets = [v4.local_addr().unwrap(), v6.local_addr().unwrap()];
        assert_eq!(reach(&named, &targets), [true, true]);

        let mut engine = open();
        let v4_conditions = [
            Condition::NativeApp(&native),
            Condition::RemotePort(targets[0].port()),
        ];
        let v6_conditions = [
            Condition::NativeApp(&native),
            Condition::RemotePort(targets[1].port()),
        ];
        let keys = engine
            .add_filters(&[
                FilterSpec {
                    name: "Game Optimizer test: block by native path, IPv4",
                    layer: Layer::ConnectV4,
                    action: Action::Block,
                    conditions: &v4_conditions,
                },
                FilterSpec {
                    name: "Game Optimizer test: block by native path, IPv6",
                    layer: Layer::ConnectV6,
                    action: Action::Block,
                    conditions: &v6_conditions,
                },
            ])
            .unwrap();
        assert_eq!(reach(&named, &targets), [false, false]);
        assert_eq!(reach(&other, &targets), [true, true]);
        assert_eq!(reach_here(&targets), [true, true]);
        engine.delete_filters(&keys).unwrap();
        assert_eq!(reach(&named, &targets), [true, true]);
    }

    /// Runs `program` as a connect child and returns each target's outcome
    /// as the child printed it: `ok`, `timed out` or `refused <code>`.
    fn outcomes(program: &Path, targets: &[std::net::SocketAddr]) -> Vec<String> {
        let list: Vec<String> = targets.iter().map(|t| t.to_string()).collect();
        let output = std::process::Command::new(program)
            .args([
                "--exact",
                "wfp::tests::connect_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CONNECT_TO, list.join(","))
            .output()
            .expect("running the connect child");
        let text = String::from_utf8_lossy(&output.stdout);
        list.iter()
            .map(|target| {
                let prefix = format!("{CONNECT_MARK} {target} ");
                // The first result shares its line with the test harness's
                // "test ... " text.
                text.lines()
                    .find_map(|l| {
                        l.trim_end()
                            .split_once(prefix.as_str())
                            .map(|(_, outcome)| outcome.to_owned())
                    })
                    .unwrap_or_else(|| panic!("no result for {target}: {text}"))
            })
            .collect()
    }

    /// What a connect refused by a WFP block reports: WSAEACCES.
    const BLOCKED: &str = "refused 10013";

    /// Set in the child of the established-connection test: where to
    /// connect and hold the connection.
    const HOLD_AT: &str = "NETWORK_ENGINE_HOLD_AT";
    const HOLD_MARK: &str = "network-engine hold";

    /// Runs only as a child of the established-connection test: connects,
    /// sends `a`, waits for a line on stdin, sends `b`, and keeps the
    /// connection until stdin closes.
    #[test]
    fn hold_child() {
        use std::io::{BufRead, Write};
        let Some(target) = std::env::var_os(HOLD_AT) else {
            return;
        };
        let address: std::net::SocketAddr = target.to_string_lossy().parse().unwrap();
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream.write_all(b"a").unwrap();
        println!("{HOLD_MARK} connected");
        let mut stdin = std::io::stdin().lock();
        let mut line = String::new();
        stdin.read_line(&mut line).unwrap();
        let sent = stream.write_all(b"b");
        println!("{HOLD_MARK} sent {sent:?}");
        while stdin.read_line(&mut line).unwrap_or(0) > 0 {}
    }

    /// A Windows Firewall rule of a test, deleted on drop. Firewall rules
    /// persist, so a test killed before the drop leaves it behind; its name
    /// says what it is, and it names only a deleted test program and a
    /// documentation address.
    struct FirewallRule(String);

    impl FirewallRule {
        fn block_out(name: String, program: &Path, address: &str) -> Self {
            let status = std::process::Command::new("netsh")
                .args(["advfirewall", "firewall", "add", "rule"])
                .arg(format!("name={name}"))
                .args(["dir=out", "action=block", "enable=yes"])
                .arg(format!("program={}", program.display()))
                .arg(format!("remoteip={address}"))
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "netsh could not add the test rule");
            Self(name)
        }

        fn exists(&self) -> bool {
            std::process::Command::new("netsh")
                .args(["advfirewall", "firewall", "show", "rule"])
                .arg(format!("name={}", self.0))
                .stdout(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        }
    }

    impl Drop for FirewallRule {
        fn drop(&mut self) {
            let _ = std::process::Command::new("netsh")
                .args(["advfirewall", "firewall", "delete", "rule"])
                .arg(format!("name={}", self.0))
                .stdout(std::process::Stdio::null())
                .status();
        }
    }

    /// GO-047 and T7 of the allowlist review: a Windows Firewall block is
    /// not undone by this product's Permit, and removing this product's
    /// rules leaves the firewall's rule in place.
    #[test]
    fn windows_firewall_rules_and_ours_leave_each_other_alone() {
        let Some(_one) = start() else { return };
        let scratch = Scratch::new("firewall");
        let named = scratch.0.join("firewall-helper.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &named).unwrap();
        let native = native_path_of(&named);
        // TEST-NET-1 (RFC 5737): never routed, so nothing real is reached.
        let offsite: std::net::SocketAddr = "192.0.2.1:9".parse().unwrap();
        let targets = [offsite];
        assert_ne!(
            outcomes(&named, &targets)[0],
            BLOCKED,
            "nothing blocks it yet"
        );

        let rule = FirewallRule::block_out(
            format!("Game Optimizer test {}", std::process::id()),
            &named,
            "192.0.2.1",
        );
        assert_eq!(
            outcomes(&named, &targets)[0],
            BLOCKED,
            "the firewall blocks it"
        );

        let mut engine = open();
        let conditions = [Condition::NativeApp(&native)];
        let permit = engine
            .add_filters(&[FilterSpec {
                name: "Game Optimizer test: permit under a firewall block",
                layer: Layer::ConnectV4,
                action: Action::Permit,
                conditions: &conditions,
            }])
            .unwrap();
        assert_eq!(
            outcomes(&named, &targets)[0],
            BLOCKED,
            "our Permit must not undo the firewall's block"
        );
        engine.delete_filters(&permit).unwrap();

        let block = engine
            .add_filters(&[FilterSpec {
                name: "Game Optimizer test: block beside a firewall block",
                layer: Layer::ConnectV4,
                action: Action::Block,
                conditions: &conditions,
            }])
            .unwrap();
        assert_eq!(outcomes(&named, &targets)[0], BLOCKED);
        assert_eq!(engine.remove_all_filters().unwrap(), block.len());
        assert!(
            rule.exists(),
            "removing our rules left the firewall's alone"
        );
        assert_eq!(
            outcomes(&named, &targets)[0],
            BLOCKED,
            "the firewall still blocks it"
        );

        drop(rule);
        assert_ne!(outcomes(&named, &targets)[0], BLOCKED);
    }

    /// T4 of the allowlist review (claim c5): a rule added while a program
    /// holds a connection applies to that connection at its next packet.
    #[test]
    fn a_rule_added_later_cuts_a_connection_already_open() {
        use std::io::{BufRead, BufReader, Read, Write};
        let Some(_one) = start() else { return };
        let scratch = Scratch::new("hold");
        let named = scratch.0.join("held-helper.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &named).unwrap();
        let native = native_path_of(&named);

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut child = std::process::Command::new(&named)
            .args([
                "--exact",
                "wfp::tests::hold_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(HOLD_AT, listener.local_addr().unwrap().to_string())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = BufReader::new(child.stdout.take().unwrap());
        let mut next_line = || {
            let mut line = String::new();
            loop {
                line.clear();
                assert!(said.read_line(&mut line).unwrap() > 0, "the child ended");
                if line.contains(HOLD_MARK) {
                    return line;
                }
            }
        };
        assert!(next_line().contains("connected"));
        let (mut held, _) = listener.accept().unwrap();
        held.set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut byte = [0u8];
        held.read_exact(&mut byte).unwrap();
        assert_eq!(&byte, b"a", "the connection works before the rule");

        let mut engine = open();
        // No NotLoopback here: the test connection is to this PC.
        let conditions = [Condition::NativeApp(&native)];
        let keys = engine
            .add_filters(&[FilterSpec {
                name: "Game Optimizer test: cut an open connection",
                layer: Layer::ConnectV4,
                action: Action::Block,
                conditions: &conditions,
            }])
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "go").unwrap();
        let sent = next_line();
        let started = std::time::Instant::now();
        let after = held.read(&mut byte);
        println!(
            "after the rule: child {} ; parent read {after:?} after {} ms",
            sent.trim(),
            started.elapsed().as_millis()
        );
        engine.delete_filters(&keys).unwrap();
        drop(stdin);
        let _ = child.wait();
        assert!(
            !matches!(after, Ok(1)),
            "the byte sent after the rule arrived: the open connection was not cut"
        );
    }

    #[test]
    fn a_rule_that_spares_loopback_still_blocks_connections_that_leave_the_pc() {
        let Some(_one) = start() else { return };
        let scratch = Scratch::new("offsite");
        let named = scratch.0.join("offsite-helper.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &named).unwrap();
        let native = native_path_of(&named);

        let local = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // TEST-NET-1 (RFC 5737): reserved for documentation, never routed,
        // so the test reaches nothing real.
        let offsite: std::net::SocketAddr = "192.0.2.1:9".parse().unwrap();
        let targets = [local.local_addr().unwrap(), offsite];
        let before = outcomes(&named, &targets);
        assert_eq!(before[0], "ok");
        assert_ne!(before[1], BLOCKED, "nothing blocks it yet");

        let mut engine = open();
        let conditions = [Condition::NativeApp(&native), Condition::NotLoopback];
        let keys = engine
            .add_filters(&[
                FilterSpec {
                    name: "Game Optimizer test: block leaving the PC, IPv4",
                    layer: Layer::ConnectV4,
                    action: Action::Block,
                    conditions: &conditions,
                },
                FilterSpec {
                    name: "Game Optimizer test: block leaving the PC, IPv6",
                    layer: Layer::ConnectV6,
                    action: Action::Block,
                    conditions: &conditions,
                },
            ])
            .unwrap();
        let during = outcomes(&named, &targets);
        assert_eq!(during[0], "ok", "loopback is spared");
        assert_eq!(during[1], BLOCKED);
        // This process is not the named program.
        assert_eq!(reach_here(&targets[..1]), [true]);

        engine.delete_filters(&keys).unwrap();
        assert_ne!(outcomes(&named, &targets)[1], BLOCKED);
    }

    // No test sends UDP under a block. On Windows 11 build 26200 such a send
    // still reports success, so its result shows nothing. The block does drop
    // it: live, a DNS server on the LAN answered before and after the block,
    // never during it. For a rule that spares loopback only another machine
    // can show that, and the tests reach none.

    /// An address on the local link that nothing should hold, on the first
    /// interface with a link-local address of its own. Such a target is off
    /// this PC and needs no IPv6 route. `None` when no interface has one.
    fn unused_link_local() -> Option<std::net::SocketAddr> {
        use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6, UdpSocket};
        let nobody = Ipv6Addr::new(0xfe80, 0, 0, 0, 0x5afe, 0x5afe, 0x5afe, 0x5afe);
        (1..=64).find_map(|interface| {
            let target = SocketAddr::V6(SocketAddrV6::new(nobody, 9, 0, interface));
            // A UDP connect only picks the address to send from.
            let socket = UdpSocket::bind("[::]:0").ok()?;
            socket.connect(target).ok()?;
            match socket.local_addr().ok()? {
                SocketAddr::V6(local) if local.ip().is_unicast_link_local() => Some(target),
                _ => None,
            }
        })
    }

    #[test]
    fn a_rule_refuses_ipv6_to_another_address_on_the_local_link() {
        use std::io::Write;
        let Some(_one) = start() else { return };
        // Not `eprintln!`, which the test harness hides: a plain run must
        // show whether this was tested.
        let Some(offsite) = unused_link_local() else {
            let _ = writeln!(std::io::stderr(), "skipped: no IPv6 link-local address");
            return;
        };
        let scratch = Scratch::new("link-local");
        let exe = std::env::current_exe().unwrap();
        let named = scratch.0.join("link-helper.exe");
        let other = scratch.0.join("link-other-helper.exe");
        std::fs::copy(&exe, &named).unwrap();
        std::fs::copy(&exe, &other).unwrap();
        let native = native_path_of(&named);
        let targets = [offsite];
        let before = outcomes(&named, &targets).remove(0);
        assert_ne!(before, BLOCKED, "nothing blocks it yet");

        let mut engine = open();
        let conditions = [Condition::NativeApp(&native), Condition::NotLoopback];
        let keys = engine
            .add_filters(&[FilterSpec {
                name: "Game Optimizer test: block the local link over IPv6",
                layer: Layer::ConnectV6,
                action: Action::Block,
                conditions: &conditions,
            }])
            .unwrap();
        let during = outcomes(&named, &targets).remove(0);
        // A copy of the same file elsewhere is not refused.
        let beside = outcomes(&other, &targets).remove(0);
        engine.delete_filters(&keys).unwrap();
        assert!(engine.owned_filters().unwrap().is_empty());
        let after = outcomes(&named, &targets).remove(0);
        let _ = writeln!(
            std::io::stderr(),
            "IPv6 link-local: before {before}, blocked {during}, copy {beside}, after {after}"
        );
        assert_eq!(during, BLOCKED);
        assert_ne!(beside, BLOCKED);
        assert_ne!(after, BLOCKED);
    }

    #[test]
    fn a_rule_refuses_ipv6_that_leaves_the_pc() {
        use std::io::{ErrorKind, Write};
        let Some(_one) = start() else { return };
        // 2001:db8::/32 (RFC 3849) is reserved for documentation, so nothing
        // real is reached.
        let offsite: std::net::SocketAddr = "[2001:db8::1]:9".parse().unwrap();
        // With no IPv6 route a connect fails before any rule is asked, so
        // this test could show nothing. A UDP connect only looks the route
        // up and sends nothing.
        match std::net::UdpSocket::bind("[::]:0").and_then(|s| s.connect(offsite)) {
            Ok(()) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::NetworkUnreachable
                        | ErrorKind::HostUnreachable
                        | ErrorKind::AddrNotAvailable
                ) =>
            {
                // Not `eprintln!`, which the test harness hides: a plain
                // run must show that this was not tested.
                let _ = writeln!(std::io::stderr(), "skipped: no IPv6 route: {e}");
                return;
            }
            Err(e) => panic!("looking up the IPv6 route: {e}"),
        }

        let scratch = Scratch::new("ipv6");
        let exe = std::env::current_exe().unwrap();
        let named = scratch.0.join("ipv6-helper.exe");
        let other = scratch.0.join("ipv6-other-helper.exe");
        std::fs::copy(&exe, &named).unwrap();
        std::fs::copy(&exe, &other).unwrap();
        let native = native_path_of(&named);
        let targets = [offsite];
        assert_ne!(
            outcomes(&named, &targets)[0],
            BLOCKED,
            "nothing blocks it yet"
        );

        let mut engine = open();
        let conditions = [Condition::NativeApp(&native), Condition::NotLoopback];
        let keys = engine
            .add_filters(&[FilterSpec {
                name: "Game Optimizer test: block leaving the PC over IPv6",
                layer: Layer::ConnectV6,
                action: Action::Block,
                conditions: &conditions,
            }])
            .unwrap();
        assert_eq!(outcomes(&named, &targets)[0], BLOCKED);
        // A copy of the same file elsewhere is not refused.
        assert_ne!(outcomes(&other, &targets)[0], BLOCKED);

        engine.delete_filters(&keys).unwrap();
        assert!(engine.owned_filters().unwrap().is_empty());
        assert_ne!(outcomes(&named, &targets)[0], BLOCKED);
    }

    #[test]
    fn a_program_path_windows_cannot_resolve_stops_the_set() {
        let Some(_one) = start() else { return };
        let mut engine = open();
        let missing = Path::new(r"C:\go-network-engine-test\no-such-program.exe");
        let good = [Condition::RemotePort(9)];
        let bad = [Condition::App(missing), Condition::RemotePort(9)];
        let result = engine.add_filters(&[
            spec("Game Optimizer test ok", &good),
            spec("Game Optimizer test missing program", &bad),
        ]);
        assert!(
            matches!(
                result,
                Err(WfpError::Call {
                    call: "FwpmGetAppIdFromFileName0",
                    ..
                })
            ),
            "{result:?}"
        );
        assert!(engine.owned_filters().unwrap().is_empty());
    }
}
