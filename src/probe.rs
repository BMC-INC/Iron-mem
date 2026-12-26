//! Opt-in offline audit for a private development database. No content output.
//! The operator supplies a dedicated directory with test.db and queries.
use crate::{
    db, retrieval,
    sqlx::{self, Row},
    vectorstore,
};
#[tokio::test]
#[ignore = "requires a private, authorized SQLite fixture"]
async fn snapshot_probe() -> anyhow::Result<()> {
    let root = std::env::var("IRONMEM_AUDIT_DIR")?;
    let db = db::Database::new(&format!("sqlite://{root}/test.db?mode=ro")).await?;
    let queries = std::fs::read_to_string(format!("{root}/queries"))?;
    let mode = std::env::var("IRONMEM_AUDIT_MODE").unwrap_or_else(|_| "lexical".into());
    let mut config = crate::config::Config::default();
    let (embedder, store): (
        Option<Box<dyn crate::embedder::Embedder>>,
        Box<dyn vectorstore::VectorStore>,
    ) = match mode.as_str() {
        "lexical" => (None, Box::new(vectorstore::BruteForceStore)),
        #[cfg(feature = "local-onnx")]
        "native" | "rerank" => {
            use crate::embedder::{Embedder, OnnxEmbedder};
            use crate::vectorstore::VectorStore;
            let model = OnnxEmbedder::new()?;
            let v = model.embed(&["qualification".into()]).await?;
            anyhow::ensure!(v[0].len() == 384 && v[0].iter().all(|x| x.is_finite()));
            let store = vectorstore::SqliteVecStore;
            anyhow::ensure!(!store.knn(&db, None, &v[0], model.id(), 5).await?.is_empty());
            if mode == "rerank" {
                crate::reranker::init(&config.rerank.cross_encoder_model);
                anyhow::ensure!(crate::reranker::is_ready());
                let ranked = crate::reranker::rerank_scored(
                    "where does the train stop?",
                    &[
                        "baking a pie".into(),
                        "the train stops at the station".into(),
                    ],
                )
                .expect("model smoke");
                anyhow::ensure!(ranked.len() == 2 && ranked[0].0 == 1 && ranked[0].1 > ranked[1].1);
            }
            (Some(Box::new(model)), Box::new(store))
        }
        _ => anyhow::bail!("unknown mode or missing local-onnx"),
    };
    config.rerank.backend = "cross_encoder_only".into();
    config.rerank.cross_encoder_max_candidates = 6;
    let mut report = String::new();
    let mut delivered = String::new();
    for q in queries.lines().filter(|s| !s.trim().is_empty()) {
        let t = std::time::Instant::now();
        let hits = if mode == "rerank" {
            retrieval::rerank_search_in_namespace(
                &db,
                embedder.as_deref(),
                store.as_ref(),
                &config,
                "local",
                None,
                q,
                5,
            )
            .await?
        } else {
            retrieval::hybrid_search_in_namespace(
                &db,
                embedder.as_deref(),
                store.as_ref(),
                "local",
                None,
                q,
                5,
            )
            .await?
        };
        let elapsed = t.elapsed().as_millis();
        let ids = hits.iter().map(|m| m.id).collect::<Vec<_>>();
        let gate = crate::egress::gate_memories_with_query(
            &db,
            hits,
            "local",
            "*",
            None,
            crate::egress::PurposeChannel::LocalOperator("ironmem:cli".into()),
            crate::egress::ConsumerCapabilities {
                reasoning_only_channel: true,
                exact_source_expansion: false,
                denial_diagnostics: false,
            },
            &crate::config::InfluenceConfig::default(),
            Some(q),
        )
        .await?;
        let permitted = crate::access::gate_ids(&gate);
        delivered += &format!("{q} {} {permitted:?}\n", t.elapsed().as_millis());
        report += &format!("{q} {elapsed} {ids:?}\n");
    }
    let tiers = &crate::metrics::snapshot()["retrieval_tiers"];
    println!("Retrieval tiers = {tiers}");
    assert_eq!(tiers["rerank_llm"]["count"], 0);
    if mode == "rerank" {
        assert!(tiers["rerank_cross_encoder"]["count"].as_u64().unwrap() > 0);
    }
    let mut matched = 0;
    let rows = sqlx::query("SELECT session_id FROM memories ORDER BY rowid DESC LIMIT 27")
        .fetch_all(&db.pool)
        .await?;
    for r in rows {
        let obs = db::get_observations_for_session(&db, &r.get::<String, _>("session_id")).await?;
        if obs
            .iter()
            .any(|o| !crate::reliability::observed(o).is_empty())
        {
            matched += 1
        }
    }
    println!("Sessions with bounded engineering signals in latest 27 rows = {matched}");
    use std::io::Write;
    std::fs::File::create_new(format!("{root}/ranking.txt"))?.write_all(report.as_bytes())?;
    std::fs::File::create_new(format!("{root}/delivered.txt"))?.write_all(delivered.as_bytes())?;
    Ok(())
}
