//! Layer enum and Layers struct
use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;
use std::str::FromStr;

#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq, Clone, Default)]
/// Layer enum
pub enum Layer {
    #[default]
    /// Physical layer
    PHY,

    /// Medium Access Control layer
    MAC,

    /// Radio Link Control layer
    RLC,

    /// Packet Data Convergence Protocol layer
    PDCP,

    /// Radio Resource Control layer
    RRC,

    /// Non Access Stratum layer
    NAS,

    /// S1 Application Protocol layer
    S1AP,

    /// Next Generation Application Protocol layer
    NGAP,

    /// X2 Application Protocol layer
    X2AP,

    /// Xn Application Protocol layer
    XNAP,

    /// M2 Application Protocol layer
    M2AP,

    /// LTE Positioning Protocol A layer
    LPPA,

    /// NR Positioning Protocol A layer
    NRPPA,

    /// GTPU layer
    GTPU,

    /// SDAP layer
    SDAP,

    /// Special layer of amarisoft
    PROD,

    /// Special layer of amarisoft
    COM,

    /// Special layer of amarisoft
    TRX,

    /// IP layer
    IP,

    /// Layer tag with no dedicated parser, kept as a raw row (merged logs only)
    #[serde(skip)]
    Other(String),
}

impl FromStr for Layer {
    type Err = ();

    fn from_str(input: &str) -> Result<Layer, Self::Err> {
        match input {
            "PHY" => Ok(Layer::PHY),
            "MAC" => Ok(Layer::MAC),
            "RLC" => Ok(Layer::RLC),
            "PDCP" => Ok(Layer::PDCP),
            "RRC" => Ok(Layer::RRC),
            "NAS" => Ok(Layer::NAS),
            "S1AP" => Ok(Layer::S1AP),
            "NGAP" => Ok(Layer::NGAP),
            "X2AP" => Ok(Layer::X2AP),
            "XNAP" => Ok(Layer::XNAP),
            "M2AP" => Ok(Layer::M2AP),
            "LPPA" => Ok(Layer::LPPA),
            "NRPPA" => Ok(Layer::NRPPA),
            "GTPU" => Ok(Layer::GTPU),
            "SDAP" => Ok(Layer::SDAP),
            "PROD" => Ok(Layer::PROD),
            "COM" => Ok(Layer::COM),
            "TRX" => Ok(Layer::TRX),
            "IP" => Ok(Layer::IP),
            _ => Err(()),
        }
    }
}

impl Layer {
    /// Layer of a bracketed header tag such as `[RRC]`. With `keep_unknown`, a
    /// well-formed tag with no dedicated layer gives [`Layer::Other`] (merged logs only).
    pub fn from_tag(tag: &str, keep_unknown: bool) -> Option<Layer> {
        let inner = tag.trim_start_matches('[').trim_end_matches(']');
        match Layer::from_str(inner) {
            Ok(layer) => Some(layer),
            Err(()) if keep_unknown && tag.len() > 2 && tag.starts_with('[') && tag.ends_with(']') => {
                Some(Layer::Other(tag[1..tag.len() - 1].to_string()))
            }
            Err(()) => None,
        }
    }
}

impl Display for Layer {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Layer::Other(tag) => write!(f, "{tag}"),
            layer => write!(f, "{layer:?}"),
        }
    }
}

#[derive(Debug, serde::Deserialize, Clone, Default)]
/// LayerLogLevel enum
pub enum LayerLogLevel {
    /// Debug log level
    Debug,

    #[default]
    /// Warn log level
    Warn,
}

impl LayerLogLevel {
    /// Check if this is the Warn level (used for skip_serializing_if)
    pub fn is_warn(&self) -> bool {
        matches!(self, LayerLogLevel::Warn)
    }
}

impl serde::Serialize for LayerLogLevel {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match *self {
            LayerLogLevel::Debug => serializer.serialize_str("debug"),
            LayerLogLevel::Warn => serializer.serialize_str("warn"),
        }
    }
}

impl Display for LayerLogLevel {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            LayerLogLevel::Debug => write!(f, "debug"),
            LayerLogLevel::Warn => write!(f, "warn"),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Default, Debug, Clone)]
/// Layers struct
pub struct Layers {
    #[serde(rename(serialize = "PHY"))]
    /// Physical layer
    pub phy: LayerLogLevel,

    #[serde(rename(serialize = "MAC"))]
    /// Medium Access Control layer
    pub mac: LayerLogLevel,

    #[serde(rename(serialize = "RLC"))]
    /// Radio Link Control layer
    pub rlc: LayerLogLevel,

    #[serde(rename(serialize = "PDCP"))]
    /// Packet Data Convergence Protocol layer
    pub pdcp: LayerLogLevel,

    #[serde(rename(serialize = "RRC"))]
    /// Radio Resource Control layer
    pub rrc: LayerLogLevel,

    #[serde(rename(serialize = "NAS"))]
    /// Non Access Stratum layer
    pub nas: LayerLogLevel,

    #[serde(rename(serialize = "S72"))]
    /// S1 Application Protocol layer
    pub s72: LayerLogLevel,

    #[serde(rename(serialize = "S1AP"))]
    /// S1 Application Protocol layer
    pub s1ap: LayerLogLevel,

    #[serde(rename(serialize = "NGAP"))]
    /// Next Generation Application Protocol layer
    pub ngap: LayerLogLevel,

    #[serde(rename(serialize = "GTPU"))]
    /// GTPU layer
    pub gtpu: LayerLogLevel,

    #[serde(rename(serialize = "X2AP"))]
    /// X2 Application Protocol layer
    pub x2ap: LayerLogLevel,

    #[serde(rename(serialize = "XnAP"))]
    /// Xn Application Protocol layer
    pub xnap: LayerLogLevel,

    #[serde(rename(serialize = "M2AP"))]
    /// M2 Application Protocol layer
    pub m2ap: LayerLogLevel,

    #[serde(rename(serialize = "LPPa"))]
    /// LTE Positioning Protocol A layer
    pub lppa: LayerLogLevel,

    #[serde(rename(serialize = "NRPPa"))]
    /// NR Positioning Protocol A layer
    pub nrppa: LayerLogLevel,

    #[serde(rename(serialize = "TRX"))]
    /// TRX layer
    pub trx: LayerLogLevel,

    #[serde(rename(serialize = "PROD"), skip_serializing_if = "LayerLogLevel::is_warn")]
    /// PROD layer (disabled by default, only sent to the server when enabled)
    pub prod: LayerLogLevel,

    #[serde(rename(serialize = "COM"), skip_serializing_if = "LayerLogLevel::is_warn")]
    /// COM layer (disabled by default, only sent to the server when enabled)
    pub com: LayerLogLevel,

    #[serde(rename(serialize = "SDAP"), skip_serializing_if = "LayerLogLevel::is_warn")]
    /// SDAP layer (not supported by all servers, skipped if warn)
    pub sdap: LayerLogLevel,

    #[serde(rename(serialize = "IP"), skip_serializing_if = "LayerLogLevel::is_warn")]
    /// IP layer (not supported by all servers, skipped if warn)
    pub ip: LayerLogLevel,
}

impl Layers {
    /// Create new Layers struct
    pub fn new() -> Self {
        Self::default()
    }

    /// Create new Layers but in an optiniated way
    pub fn new_optiniated() -> Self {
        let mut layers = Layers::new();
        // Add default visible layers here :
        layers.rrc = LayerLogLevel::Debug;
        layers.phy = LayerLogLevel::Debug;
        layers
    }

    /// Check if a specific layer is enabled (Debug level)
    pub fn is_layer_enabled(&self, layer: &Layer) -> bool {
        match layer {
            Layer::PHY => matches!(self.phy, LayerLogLevel::Debug),
            Layer::MAC => matches!(self.mac, LayerLogLevel::Debug),
            Layer::RLC => matches!(self.rlc, LayerLogLevel::Debug),
            Layer::PDCP => matches!(self.pdcp, LayerLogLevel::Debug),
            Layer::RRC => matches!(self.rrc, LayerLogLevel::Debug),
            Layer::NAS => matches!(self.nas, LayerLogLevel::Debug),
            Layer::S1AP => matches!(self.s1ap, LayerLogLevel::Debug),
            Layer::NGAP => matches!(self.ngap, LayerLogLevel::Debug),
            Layer::X2AP => matches!(self.x2ap, LayerLogLevel::Debug),
            Layer::XNAP => matches!(self.xnap, LayerLogLevel::Debug),
            Layer::M2AP => matches!(self.m2ap, LayerLogLevel::Debug),
            Layer::LPPA => matches!(self.lppa, LayerLogLevel::Debug),
            Layer::NRPPA => matches!(self.nrppa, LayerLogLevel::Debug),
            Layer::GTPU => matches!(self.gtpu, LayerLogLevel::Debug),
            Layer::SDAP => matches!(self.sdap, LayerLogLevel::Debug),
            Layer::PROD => matches!(self.prod, LayerLogLevel::Debug),
            Layer::COM => matches!(self.com, LayerLogLevel::Debug),
            Layer::TRX => matches!(self.trx, LayerLogLevel::Debug),
            Layer::IP => matches!(self.ip, LayerLogLevel::Debug),
            Layer::Other(_) => true,
        }
    }

    /// Create new Layers struct with all debug (except SDAP which causes issues with some servers)
    pub fn all_debug() -> Self {
        Self {
            phy: LayerLogLevel::Debug,
            mac: LayerLogLevel::Debug,
            rlc: LayerLogLevel::Debug,
            pdcp: LayerLogLevel::Debug,
            rrc: LayerLogLevel::Debug,
            nas: LayerLogLevel::Debug,
            s72: LayerLogLevel::Debug,
            s1ap: LayerLogLevel::Debug,
            ngap: LayerLogLevel::Debug,
            gtpu: LayerLogLevel::Debug,
            x2ap: LayerLogLevel::Debug,
            xnap: LayerLogLevel::Debug,
            m2ap: LayerLogLevel::Debug,
            lppa: LayerLogLevel::Debug,
            nrppa: LayerLogLevel::Debug,
            trx: LayerLogLevel::Warn,
            prod: LayerLogLevel::Warn,
            com: LayerLogLevel::Warn,
            sdap: LayerLogLevel::Warn, // Keep Warn - SDAP causes issues with some servers
            ip: LayerLogLevel::Warn,
        }
    }
}
