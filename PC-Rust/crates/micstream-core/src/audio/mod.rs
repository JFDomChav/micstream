//! Enumeración de dispositivos y streams de audio (cpal/WASAPI).

pub mod capture;
pub mod devices;
pub mod output;

pub use capture::{build_input, select_capture, CapturePlan};
pub use devices::{
    candidate_output_devices, find_default_output, find_vb_cable, find_vb_cable_input,
    list_input_devices, list_output_devices, select_input as select_input_device,
    select_output as select_output_device, DeviceInfo,
};
pub use output::{build_output, select_output, OutputPlan};
