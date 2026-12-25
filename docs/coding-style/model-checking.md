# Coding style for model checking

A reviewer should be able to follow one recovery attempt in the controller and explain what could interrupt it from the model. Keep those two questions separate. The controller decides what to do next. The model chooses which external event happens next and checks what the controller did.

## 1. Keep decision order visible

Read [`Recovery::advance`](../../crates/operator/src/controller/recovery.rs) in execution order. For a staged backup, a copy can finish in the same reconciliation that observes a cancellation. The order of the checks determines whether the controller remembers the cancellation and withholds upload permission.

Keep competing conditions close together. Extract a pure function when it names a rule that a reader can understand independently. For example, `should_abort(run, pod, cancel, now)` combines several reasons to abandon a run. Passing in `now` makes the deadline boundary easy to test. The caller still decides when the rule applies and how to restore the workload.

| Change                                                          | Where it belongs                                   |
| --------------------------------------------------------------- | -------------------------------------------------- |
| Treat a failed init container as a reason to abort              | The production failure check and its focused tests |
| Decide whether cancellation takes priority over copy completion | The recovery branch where those conditions meet    |
| Simulate a worker disappearing before the next reconciliation   | An event in the test model                         |
| Check that upload requires successful copying                   | A property over the observed result                |

For example, `backup_phase` selects the next phase from the run and whether it must wait for the workload to stop. The caller reads the pod list only when needed. Both the initial validation path and the scale-down path use the same rule. After the restore patch, `restored_phase` checks ownership, replica count, and readiness before returning the run result.

Introduce a shared decision type only when several production callers need the same result. A model that can already call the reconciler gives us little reason to split a short branch across an observer, a decision enum, and an executor.

## 2. Exercise the production transition

The [model](../../crates/model/src/recovery.rs) uses the [cluster fixture](../../crates/model/src/cluster.rs). Each reconciliation seeds `kube-fake-client` from the persisted objects and reads them back afterward. Strip server-generated metadata that would make equivalent states compare differently. That exercises the same ordering, ownership checks, and patch construction as the controller.

### Avoid predicting the controller's response

```rust
// This event assumes that the controller noticed the failure and began recovery.
Event::CopyFailed => {
    c.complete("copy", 1);
    c.plan["status"]["phase"] = json!("Restoring");
}
```

### Report only what the environment changed

```rust
Event::CopyFailed => {
    c.complete("copy", 1);
    next.copy_exit = Some(1);
}
```

The next event could be reconciliation, a deletion request, or worker replacement. Keeping those steps separate allows the checker to explore different orders. The model retains the exit code as evidence even if the worker is later replaced.

## 3. Put failures at a specific write boundary

For a crash, identify which writes reached the API server. Consider a controller that has just restored a Deployment after a failed copy.

| Point in time                            | Deployment                             | BackupPlan      |
| ---------------------------------------- | -------------------------------------- | --------------- |
| Before the restore patch                 | Zero replicas, owned by the worker     | `Copying`       |
| After the patch, before the status write | One desired replica, ownership cleared | Still `Copying` |
| After a normal status write              | One desired replica, ownership cleared | `Restoring`     |

`CrashAfterScale` preserves the patched workload and puts the plan back at its previous persisted value. The next reconciliation has to interpret the middle row. Resetting the whole cluster would erase the successful patch. Keeping both writes would hide the interruption.

Keep desired replicas and observed readiness separate. A successful restore patch requests a replica. A later `WorkloadReady` event tells the controller that the restored workload is available.

## 4. Check outcomes independently

Write each property in terms of facts a reviewer can inspect. Calling the production decision predicate inside its own assertion can reproduce the same mistake on both sides.

For the staged backup fixture, `Running` grants upload permission. Check the recorded copy result, the original worker UID, workload readiness, and the absence of a deletion request. A direct backup gives `Running` a different meaning, so revisit the property before adding that scenario.

- Use `always` for safety. A failed run must have released its stop.
- Use `sometimes` for reachability. Show that a restarted controller can still grant upload permission. Otherwise, a controller that always fails could pass the upload safety check.
- Use `eventually` for progress on terminating paths. State the assumptions that let those paths finish. The current check cannot establish recovery during an indefinite API outage or an endless retry cycle.

## 5. Keep counterexamples reproducible

Represent only distinctions that affect the next decision or a property. The current model uses two deadline values, one expired and one in the future. A focused test can check the exact instant when `now == deadline`. Storing every wall-clock timestamp in the model would create new states without changing that decision.

When adding an event, describe when it can occur, what it changes, and how many times it can occur. Keep the fields that explain its effects visible in the snapshot's debug output. Document bounds such as one crash per run in the [scenario guide](../development.md#explore-recovery-scenarios).

When a property fails, replay the shortest reported sequence with `make serve-model`. Check the simulated API behavior against the intended Kubernetes behavior. If the controller is wrong, preserve the sequence as a focused regression test and rerun `make test-model`. Use `make test-envtest` to verify API server behavior and `make test-kind` for scenarios that require running pods.
