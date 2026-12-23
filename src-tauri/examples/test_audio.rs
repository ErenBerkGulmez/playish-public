use cpal::traits::{DeviceTrait, HostTrait};

fn main() {
    let host = cpal::default_host();
    println!("Host: {:?}", host.id());

    if let Some(out) = host.default_output_device() {
        println!("Default Output Device: {}", out.name().unwrap_or_default());
        if let Ok(config) = out.default_output_config() {
            println!("  Output Config: sample_rate={}, channels={}, format={:?}",
                config.sample_rate().0, config.channels(), config.sample_format());
        } else {
            println!("  Output default_output_config() FAILED!");
        }
    } else {
        println!("No default output device!");
    }

    if let Some(inp) = host.default_input_device() {
        println!("Default Input Device: {}", inp.name().unwrap_or_default());
        if let Ok(config) = inp.default_input_config() {
            println!("  Input Config: sample_rate={}, channels={}, format={:?}",
                config.sample_rate().0, config.channels(), config.sample_format());
        } else {
            println!("  Input default_input_config() FAILED!");
        }
    } else {
        println!("No default input device!");
    }
}
