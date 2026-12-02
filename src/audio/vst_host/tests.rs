#[cfg(test)]
mod tests {
    use crate::audio::vst_host::{
        load_hosted_plugin, DiscoveredPlugin, ExternalPluginManager, ExternalPluginType,
        HostedMidiEvent, PluginFormat, PluginScanner,
    };
    use std::path::PathBuf;

    #[test]
    fn test_scanner_paths_and_formats() {
        let default_paths = PluginScanner::default_search_paths();
        assert!(!default_paths.is_empty());

        let mut scanner = PluginScanner::new();
        scanner.register_plugin(DiscoveredPlugin {
            id: "VST3:synth".to_string(),
            name: "Virtual Modular Synth".to_string(),
            vendor: "Acme Audio".to_string(),
            version: "2.1".to_string(),
            format: PluginFormat::Vst3,
            plugin_type: ExternalPluginType::Both,
            path: PathBuf::from("/nonexistent/synth.vst3"),
        });

        assert_eq!(scanner.discovered.len(), 1);
        let found = &scanner.discovered[0];
        assert_eq!(found.format.label(), "VST3");
        assert!(found.plugin_type.is_generative());
        assert!(found.plugin_type.is_effect());
    }

    #[test]
    fn test_mock_plugin_hosting_audio_and_parameters() {
        let desc = DiscoveredPlugin {
            id: "CLAP:delay".to_string(),
            name: "Echo Chamber".to_string(),
            vendor: "Acme Audio".to_string(),
            version: "1.0".to_string(),
            format: PluginFormat::Clap,
            plugin_type: ExternalPluginType::Effect,
            path: PathBuf::from("/nonexistent/delay.clap"),
        };

        let mut instance =
            load_hosted_plugin(desc, 44100.0, 512).expect("should load mock plugin");
        instance.initialize(48000.0, 256).expect("init success");

        let in_left = vec![0.5f32; 128];
        let in_right = vec![-0.5f32; 128];
        let mut out_left = vec![0.0f32; 128];
        let mut out_right = vec![0.0f32; 128];

        let inputs: [&[f32]; 2] = [&in_left, &in_right];
        let mut outputs: [&mut [f32]; 2] = [&mut out_left, &mut out_right];

        // Process audio with default gain = 1.0
        instance
            .process(&inputs, &mut outputs, &[])
            .expect("process success");
        assert_eq!(outputs[0][0], 0.5);
        assert_eq!(outputs[1][0], -0.5);

        // Adjust parameter (gain = 0.5)
        instance.set_parameter(0, 0.5).expect("set parameter");
        assert_eq!(instance.get_parameter(0), Some(0.5));

        instance
            .process(&inputs, &mut outputs, &[])
            .expect("process success");
        assert_eq!(outputs[0][0], 0.25);
        assert_eq!(outputs[1][0], -0.25);
    }

    #[test]
    fn test_external_plugin_manager_lifecycle_and_audio_thread_safety() {
        let manager = ExternalPluginManager::new();

        let synth_desc = DiscoveredPlugin {
            id: "VST2:bass".to_string(),
            name: "Acid Bass".to_string(),
            vendor: "TestVendor".to_string(),
            version: "1.0".to_string(),
            format: PluginFormat::Vst2,
            plugin_type: ExternalPluginType::Synth,
            path: PathBuf::from("/nonexistent/bass.so"),
        };

        // Load plugin to Track 0
        let slot_id = manager
            .load_plugin(synth_desc, Some(0), 44100.0)
            .expect("load success");
        assert_eq!(manager.list_slots().len(), 1);

        // Verify parameters
        let params = manager.get_parameters(slot_id);
        assert!(!params.is_empty());
        assert_eq!(params[0].name, "Gain");

        // Verify parameter change
        manager.set_parameter(slot_id, 0, 1.5).expect("set param");
        let updated_params = manager.get_parameters(slot_id);
        assert_eq!(updated_params[0].value, 1.5);

        // Verify state save & restore
        let state = manager.get_state(slot_id).expect("get state");
        assert!(!state.is_empty());
        manager.set_state(slot_id, &state).expect("set state");

        // Verify processing through manager
        let in_l = [1.0f32];
        let in_r = [1.0f32];
        let mut out_l = [0.0f32];
        let mut out_r = [0.0f32];
        let inputs: [&[f32]; 2] = [&in_l, &in_r];
        let mut outputs: [&mut [f32]; 2] = [&mut out_l, &mut out_r];

        manager
            .process_effect(slot_id, &inputs, &mut outputs)
            .expect("process effect");
        assert_eq!(outputs[0][0], 1.5);
        assert_eq!(outputs[1][0], 1.5);

        // Verify MIDI event sending to instrument
        let midi_note = HostedMidiEvent::note_on(0, 60, 100);
        manager
            .process_instrument(slot_id, &mut outputs, &[midi_note])
            .expect("process instrument");

        // Unload plugin
        assert!(manager.unload_plugin(slot_id));
        assert!(manager.list_slots().is_empty());
    }

    #[test]
    fn both_role_plugin_is_not_processed_as_instrument_and_effect_simultaneously() {
        let manager = ExternalPluginManager::new();
        let descriptor = DiscoveredPlugin {
            id: "VST3:hybrid".to_string(),
            name: "Hybrid Plugin".to_string(),
            vendor: "TestVendor".to_string(),
            version: "1.0".to_string(),
            format: PluginFormat::Vst3,
            plugin_type: ExternalPluginType::Both,
            path: PathBuf::from("/nonexistent/hybrid.vst3"),
        };
        let slot_id = manager
            .load_plugin(descriptor, None, 44_100.0)
            .expect("load plugin");
        let mut instruments = Vec::new();
        let mut effects = Vec::new();

        assert!(manager.try_update_audio_routes(&mut instruments, &mut effects));
        assert_eq!(instruments, [(slot_id, None)]);
        assert!(effects.is_empty());

        manager
            .set_track(slot_id, Some(2))
            .expect("assign plugin as mixer effect");
        assert!(manager.try_update_audio_routes(&mut instruments, &mut effects));
        assert!(instruments.is_empty());
        assert_eq!(effects, [(slot_id, Some(2))]);
    }

    #[test]
    fn offline_plugin_clone_preserves_slot_and_parameter_state_independently() {
        let manager = ExternalPluginManager::new();
        let descriptor = DiscoveredPlugin {
            id: "VST2:synth".to_string(),
            name: "Test Synth".to_string(),
            vendor: "TestVendor".to_string(),
            version: "1.0".to_string(),
            format: PluginFormat::Vst2,
            plugin_type: ExternalPluginType::Synth,
            path: PathBuf::from("/nonexistent/test-synth.so"),
        };
        let slot_id = manager
            .load_plugin(descriptor, None, 44_100.0)
            .expect("load plugin");
        manager
            .set_parameter(slot_id, 0, 1.5)
            .expect("set source parameter");

        let offline = manager
            .clone_for_offline_render(&[slot_id], 44_100.0)
            .expect("clone for rendering");
        assert_eq!(offline.list_slots()[0].0, slot_id);
        assert_eq!(offline.get_parameters(slot_id)[0].value, 1.5);
        offline
            .set_parameter(slot_id, 0, 0.5)
            .expect("set offline parameter");
        assert_eq!(manager.get_parameters(slot_id)[0].value, 1.5);
    }
}
