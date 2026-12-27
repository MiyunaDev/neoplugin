use serde_json::json;
use std::sync::Arc;
use uee_broker::{
    DeliveryMode, EventDispatcher, EventFilter, EventPolicyConfig, EventPolicyManager,
    EventPublisherKind, EventSource, EventSubscriptionManager, ExtensionServiceDescriptor,
    InMemoryEventJournal, InMemoryHostEventBridge, InterExtensionBroker, InternalEventBus,
    MessageOptions, PersistentEventJournal, ServiceRegistry, SubscriptionOwner,
    SubscriptionScope, UeeEvent, PERM_MESSAGING_BROADCAST, PERM_MESSAGING_RECEIVE,
    PERM_MESSAGING_REQUEST, PERM_MESSAGING_SEND,
};
use uee_core::UeeError;
use uee_permissions::{PermissionConstraints, PermissionGrant, PermissionStatus, PermissionStore};

fn grant_cap(store: &PermissionStore, plugin_id: &str, cap: &str) {
    store.grant(PermissionGrant {
        plugin_id: plugin_id.into(),
        capability: cap.into(),
        status: PermissionStatus::Granted,
        constraints: PermissionConstraints::default(),
    });
}

#[tokio::test]
async fn per_domain_bus_and_dispatcher_deliver_and_redact() {
    let bus = Arc::new(InternalEventBus::new(32));
    let subs = Arc::new(EventSubscriptionManager::new(16));
    let policy = Arc::new(EventPolicyManager::default());
    let dispatcher = EventDispatcher::new(bus.clone(), subs.clone(), policy);

    let bridge = Arc::new(InMemoryHostEventBridge::new(
        "test-host",
        vec!["download".into()],
    ));
    dispatcher.register_bridge(bridge.clone());

    let mut bus_rx = bus.subscribe_domain("download");
    let (_sub, mut sub_rx) = dispatcher
        .subscribe(
            "download.*",
            SubscriptionScope::Host("desktop".into()),
            SubscriptionOwner {
                host_id: Some("desktop".into()),
                ..Default::default()
            },
            Some(EventFilter {
                category: Some("download".into()),
                ..Default::default()
            }),
            DeliveryMode::Ephemeral,
            false,
        )
        .unwrap();

    let ev = UeeEvent::new(
        "download.completed",
        EventSource::core("download-manager"),
        json!({
            "itemId": "ep-1",
            "authorization": "Bearer super-secret-token",
            "nested": { "apiKey": "key-123", "ok": true }
        }),
    )
    .with_correlation("corr-1");

    let outcome = dispatcher
        .dispatch(&EventPublisherKind::Core, ev)
        .await
        .unwrap();
    assert_eq!(outcome.bus_receivers, 1);
    assert_eq!(outcome.delivered_subscribers, 1);
    assert_eq!(outcome.forwarded_bridges, 1);

    let bus_ev = bus_rx.recv().await.unwrap();
    assert_eq!(bus_ev.payload["authorization"], "[REDACTED]");
    assert_eq!(bus_ev.payload["nested"]["apiKey"], "[REDACTED]");
    assert_eq!(bus_ev.payload["nested"]["ok"], true);

    let sub_ev = sub_rx.recv().await.unwrap();
    assert_eq!(sub_ev.correlation_id.as_deref(), Some("corr-1"));
    assert_eq!(bridge.received_events().len(), 1);
}

#[tokio::test]
async fn policy_blocks_reserved_namespaces_and_spoofing_but_allows_custom() {
    let bus = Arc::new(InternalEventBus::new(16));
    let subs = Arc::new(EventSubscriptionManager::new(16));
    let policy = Arc::new(EventPolicyManager::new(EventPolicyConfig {
        max_payload_bytes: 256,
        max_subscriptions_per_extension: 4,
    }));
    let dispatcher = EventDispatcher::new(bus, subs, policy);

    let reserved = UeeEvent::new(
        "engine.stopped",
        EventSource::extension("ext.a"),
        json!({}),
    );
    let err = dispatcher
        .dispatch(&EventPublisherKind::Extension("ext.a".into()), reserved)
        .await
        .unwrap_err();
    assert!(matches!(err, UeeError::Security(_)));

    let other_custom = UeeEvent::new(
        "extension.ext_b.custom.ping",
        EventSource::extension("ext_a"),
        json!({}),
    );
    let err = dispatcher
        .dispatch(&EventPublisherKind::Extension("ext_a".into()), other_custom)
        .await
        .unwrap_err();
    assert!(matches!(err, UeeError::Security(_)));

    let oversized = UeeEvent::new(
        "extension.ext_a.custom.big",
        EventSource::extension("ext_a"),
        json!({ "data": "x".repeat(512) }),
    );
    let err = dispatcher
        .dispatch(&EventPublisherKind::Extension("ext_a".into()), oversized)
        .await
        .unwrap_err();
    assert!(matches!(err, UeeError::QuotaExceeded(_)));

    let valid_custom = UeeEvent::new(
        "extension.ext_a.custom.ready",
        EventSource::extension("ext_a"),
        json!({ "ok": true }),
    );
    dispatcher
        .dispatch(&EventPublisherKind::Extension("ext_a".into()), valid_custom)
        .await
        .unwrap();
}

#[tokio::test]
async fn subscription_auto_cleanup_and_slow_subscriber_isolation() {
    let bus = Arc::new(InternalEventBus::new(16));
    let subs = Arc::new(EventSubscriptionManager::new(16));
    let policy = Arc::new(EventPolicyManager::default());
    let dispatcher = EventDispatcher::new(bus, subs.clone(), policy)
        .with_subscriber_queue_capacity(2);

    let (_sub1, _slow_rx) = dispatcher
        .subscribe(
            "download.progress",
            SubscriptionScope::Extension("ext.slow".into()),
            SubscriptionOwner {
                extension_id: Some("ext.slow".into()),
                ..Default::default()
            },
            None,
            DeliveryMode::Ephemeral,
            false,
        )
        .unwrap();

    let (_sub2, mut fast_rx) = dispatcher
        .subscribe(
            "download.progress",
            SubscriptionScope::SourceInstance("inst-1".into()),
            SubscriptionOwner {
                source_instance_id: Some("inst-1".into()),
                ..Default::default()
            },
            None,
            DeliveryMode::Ephemeral,
            false,
        )
        .unwrap();

    // Send 4 events without draining _slow_rx (capacity 2).
    for i in 0..4 {
        let ev = UeeEvent::new(
            "download.progress",
            EventSource::core("dl"),
            json!({ "pct": i * 25 }),
        );
        dispatcher
            .dispatch(&EventPublisherKind::Core, ev)
            .await
            .unwrap();
        // Drain fast_rx immediately.
        assert!(fast_rx.recv().await.is_some());
    }
    assert_eq!(dispatcher.dropped_ephemeral_count(), 2);

    // Cleanup by extension and source instance.
    assert_eq!(dispatcher.cleanup_extension("ext.slow"), 1);
    assert_eq!(dispatcher.cleanup_source_instance("inst-1"), 1);
    assert_eq!(subs.count(), 0);
}

#[tokio::test]
async fn persistent_journal_idempotency_ack_and_replay() {
    let journal = Arc::new(InMemoryEventJournal::new(100));
    let bus = Arc::new(InternalEventBus::new(16));
    let subs = Arc::new(EventSubscriptionManager::new(16));
    let policy = Arc::new(EventPolicyManager::default());
    let dispatcher = EventDispatcher::new(bus, subs, policy).with_journal(journal.clone());

    let ev1 = UeeEvent::new(
        "repository.synced",
        EventSource::core("repo"),
        json!({ "repo": "main" }),
    )
    .with_persistent();
    let ev1_dup = ev1.clone();

    let out1 = dispatcher
        .dispatch(&EventPublisherKind::Core, ev1)
        .await
        .unwrap();
    let seq1 = out1.sequence.unwrap();
    assert_eq!(seq1, 1);

    // Idempotent append with same event_id returns same sequence.
    let dup_seq = journal.append(ev1_dup.into_json_event().unwrap(), None).await.unwrap();
    assert_eq!(dup_seq, seq1);

    let ev2 = UeeEvent::new(
        "repository.extension.discovered",
        EventSource::core("repo"),
        json!({ "id": "ext.new" }),
    )
    .with_persistent();
    let out2 = dispatcher
        .dispatch(&EventPublisherKind::Core, ev2)
        .await
        .unwrap();
    assert_eq!(out2.sequence, Some(2));

    // Replay before ack returns both.
    let replayed = journal.replay("sub-1", None, 10).await.unwrap();
    assert_eq!(replayed.len(), 2);

    // Ack first event, replay returns only second.
    journal
        .acknowledge("sub-1", &out1.event_id)
        .await
        .unwrap();
    let replayed_after = journal.replay("sub-1", None, 10).await.unwrap();
    assert_eq!(replayed_after.len(), 1);
    assert_eq!(replayed_after[0].sequence, 2);
}

#[tokio::test]
async fn inter_extension_broker_permissions_request_timeout_and_discovery() {
    let perms = Arc::new(PermissionStore::new());
    let registry = Arc::new(ServiceRegistry::new());
    let broker = Arc::new(InterExtensionBroker::new(perms.clone(), registry.clone()));

    registry
        .register(ExtensionServiceDescriptor {
            service_id: "meta.v1".into(),
            extension_id: "ext.meta".into(),
            service_version: "1.0.0".into(),
            capabilities: vec!["metadata".into()],
            description: Some("Metadata resolver".into()),
        })
        .unwrap();

    assert_eq!(registry.discover(Some("metadata")).len(), 1);

    let mut meta_rx = broker.register_mailbox("ext.meta", 8);

    // Without permissions, send fails.
    let err = broker
        .send("ext.caller", "ext.meta", "ping", json!({}))
        .await
        .unwrap_err();
    assert!(matches!(err, UeeError::PermissionDenied(_)));

    // Grant required permissions.
    grant_cap(&perms, "ext.caller", PERM_MESSAGING_SEND);
    grant_cap(&perms, "ext.caller", PERM_MESSAGING_REQUEST);
    grant_cap(&perms, "ext.caller", PERM_MESSAGING_BROADCAST);
    grant_cap(&perms, "ext.meta", PERM_MESSAGING_RECEIVE);

    // Fire-and-forget send.
    broker
        .send("ext.caller", "ext.meta", "notify", json!({ "x": 1 }))
        .await
        .unwrap();
    let msg = meta_rx.recv().await.unwrap();
    assert_eq!(msg.message_type, "notify");

    // Request-response.
    let handle = tokio::spawn(async move {
        let req = meta_rx.recv().await.unwrap();
        if let Some(reply) = req.reply_tx {
            let _ = reply.send(Ok(json!({ "title": "Resolved" })));
        }
        // Hold rx for timeout test.
        let _req2 = meta_rx.recv().await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    });

    let resp = broker
        .request(
            "ext.caller",
            "ext.meta",
            "resolve",
            json!({ "id": 42 }),
            MessageOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(resp["title"], "Resolved");

    // Request timeout when target does not reply.
    let timeout_err = broker
        .request(
            "ext.caller",
            "ext.meta",
            "slow",
            json!({}),
            MessageOptions {
                timeout_ms: 20,
                max_response_bytes: 1024,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(timeout_err, UeeError::Timeout(_)));

    let _ = handle.await;

    // Broadcast.
    let _rx_b = broker.register_mailbox("ext.meta", 4);
    let results = broker
        .broadcast(
            "ext.caller",
            &["ext.meta".into(), "ext.missing".into()],
            "announce",
            json!({ "ok": true }),
        )
        .await
        .unwrap();
    assert!(results[0].1.is_ok());
    assert!(results[1].1.is_err());
}
