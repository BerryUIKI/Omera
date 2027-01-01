# Omera documentation

This directory contains the engineering and user documentation for Omera. The
project README is the best starting point for features, downloads and a quick
overview.

## Start here

- [Project README](../README.md) — features, screenshots, downloads and build steps
- [Architecture](ARCHITECTURE.md) — system layers, crate responsibilities and frontend design
- [Roadmap](ROADMAP.md) — delivered milestones, current work and future plans
- [1.0 scope and release plan](OMERA_1.0_SCOPE_AND_RELEASE_PLAN.md) — the frozen 1.0 scope, Eagle import format and release train
- [1.0 milestone impact](OMERA_1.0_MILESTONE_IMPACT.md) — how Milestones 21–23 and the 0.8.0 → 0.9.0 → 1.0.0 train change the roadmap
- [Performance](PERFORMANCE.md) — gallery, thumbnail and scanning performance model
- [Ingestion and stacking](INGESTION_AND_STACKING.md) — folder modes, AIGC pipeline and stacks
- [Trunk-based workflow](TRUNK_BASED_WORKFLOW.md) — how the `main`-only branch model replaced `dev`
- [Brand and design system](brand/README.md) — the identity the interface implements, and where each asset lives

## Interfaces and contracts

- [API contracts](API_CONTRACTS.md) — IPC wire conventions, DTOs and behavior
- [IPC reference](IPC_REFERENCE.md) — generated inventory of registered Tauri commands
- [Storage evolution](STORAGE_EVOLUTION.md) — schema direction and migration policy
- [Metadata preservation](METADATA_PRESERVATION.md) — derivative and export metadata rules

## Operations

- [Releasing](RELEASING.md) — versioning, tagging and release preflight
- [Signed updates](SIGNED_UPDATES.md) — update trust, signing and qualification
- [Stabilization execution](STABILIZATION_EXECUTION.md) — current review-fix ledger
- [Legacy migration](OMERA_MIGRATION.md) — Berry-to-Omera discovery, import and cleanup policy

## Design proposals

Documents that settle an approach before implementation. They are not
statements about shipped behavior.

- [Motion score design](MOTION_SCORE_DESIGN.md) — algorithm, persistence and compute trigger for the last Milestone 15 facet
- [Image transformation plan](IMAGE_TRANSFORM_PLAN.md) — export, import and batch transform phases
- [Multi-database collaboration RFC](MULTI_DATABASE_COLLABORATION_RFC.md) — deferred remote database direction
- [Team libraries and collaboration plan](TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md) — agreed model for one library per team, personal libraries and long-term accounts/permissions
- [Media sources and device alignment](MEDIA_SOURCES_AND_DEVICE_ALIGNMENT.md) — multi-source, mirrored and offline media, per-device root binding and availability states
- [Browser capture extension plan](BROWSER_EXTENSION_PLAN.md) — correctness fixes, qualification and growth plan for the Omera Capture extension and its loopback endpoint

## User wiki

- [English wiki](wiki/en/Home.md)
- [Wiki index](wiki/README.md) — language selector and translated guides

## Contributing

- [Contributing guide](../CONTRIBUTING.md)
- [Agent and contributor rules](../AGENTS.md)
- [Branch policy](../BRANCH_POLICY.md)

## Historical documents

These files preserve earlier planning or validation snapshots. They are useful
for context but are not the current source of truth:

- [Engineering handoff](ENGINEERING_HANDOFF.md)
- [Delivery roadmap](DELIVERY_ROADMAP.md)
- [Task assignment board](TASK_ASSIGNMENT_BOARD.md)
- [Validation status](VALIDATION_STATUS.md)
