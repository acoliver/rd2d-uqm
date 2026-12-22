use super::*;
use crate::automation::script::{
    ActivityAssertion, SetMenuKeyStep, TapMenuKeyStep, WaitInputTicksStep,
};

const CALLBACK_LIMIT: usize = 32;

fn run_script(actions: &[Action]) -> (Vec<EffectPlan>, SchedulerState) {
    let config = SchedulerConfig {
        actions,
        transitions: &[],
    };
    let mut state = SchedulerState::initial();
    let mut effects = Vec::new();
    for _ in 0..CALLBACK_LIMIT {
        if state.is_terminal() {
            return (effects, state);
        }
        let transition = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
        effects.push(transition.effects);
        state = transition.new_state;
    }
    panic!("script did not reach a terminal state within {CALLBACK_LIMIT} callbacks");
}

fn case_one_script() -> Vec<Action> {
    vec![
        Action::WaitInputTicks(WaitInputTicksStep { count: 2 }),
        Action::SetMenuKey(SetMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
        }),
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 3,
            settle: 2,
        }),
        Action::AssertActivity(ActivityAssertion { mask: 0, equals: 0 }),
        Action::Finish,
    ]
}

fn write_down() -> EffectPlan {
    EffectPlan {
        write_key: Some((MenuKey::Down, 1)),
        ..EffectPlan::none()
    }
}

fn held_down() -> EffectPlan {
    EffectPlan {
        write_key: Some((MenuKey::Down, 1)),
        held_repeat_key: Some(MenuKey::Down),
        ..EffectPlan::none()
    }
}

fn release_down() -> EffectPlan {
    EffectPlan {
        release_key: Some(MenuKey::Down),
        ..EffectPlan::none()
    }
}

#[test]
fn wait_set_tap_assert_finish_reports_each_callback() {
    let (effects, state) = run_script(&case_one_script());
    assert_eq!(
        effects,
        vec![
            EffectPlan::none(),
            EffectPlan::none(),
            write_down(),
            write_down(),
            held_down(),
            held_down(),
            release_down(),
            EffectPlan::none(),
            EffectPlan::none(),
            EffectPlan::none(),
            EffectPlan::none(),
        ]
    );
    assert_eq!(effects.len(), 11);
    assert_eq!(state.terminal, Some(TerminalOutcome::FinishComplete));
}

#[test]
fn zero_wait_and_minimal_tap_advance_in_four_callbacks() {
    let actions = vec![
        Action::WaitInputTicks(WaitInputTicksStep { count: 0 }),
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 1,
            settle: 0,
        }),
        Action::Finish,
    ];
    let (effects, state) = run_script(&actions);
    assert_eq!(
        effects,
        vec![
            EffectPlan::none(),
            write_down(),
            release_down(),
            EffectPlan::none()
        ]
    );
    assert_eq!(effects.len(), 4);
    assert_eq!(state.terminal, Some(TerminalOutcome::FinishComplete));
}

#[test]
fn finished_script_ignores_further_input_and_present() {
    let actions = case_one_script();
    let config = SchedulerConfig {
        actions: &actions,
        transitions: &[],
    };
    let (_, finished) = run_script(&actions);
    let by_input = scheduler_reduce(&finished, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(by_input.new_state, finished);
    assert!(by_input.effects.is_empty());
    let by_present = scheduler_reduce(
        &finished,
        &config,
        SchedulerEvent::CommittedPresent {
            generation: CaptureGeneration(0),
        },
    );
    assert_eq!(by_present.new_state, finished);
    assert!(by_present.effects.is_empty());
}
