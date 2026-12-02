# Product Vision

## Vision

Build an open-source platform that lets developers, IT consultants, business analysts and enterprise
teams create business applications quickly through a visual application builder, declarative
metadata, reusable components and an extensible backend runtime.

The end goal combines **the productivity of Oracle APEX, the flexibility of modern web frameworks,
the speed of Rust, the portability of containers and AI-assisted development.**

## Positioning

| Platform | Positioning |
|---|---|
| Oracle APEX | Low-code, Oracle ecosystem |
| Microsoft Power Apps | Low-code, Microsoft ecosystem |
| Retool | Internal tool builder |
| Appsmith | Open-source internal application platform |
| Budibase | Low-code business apps |
| OutSystems | Enterprise low-code |
| **RustAPEX** | **Open-source, Rust runtime, database-agnostic enterprise application platform** |

RustAPEX does **not** aim to be a 100 % Oracle APEX clone. It delivers the capabilities that matter
most for enterprise applications first and widens compatibility gradually.

## Product principles

| Principle | Meaning |
|---|---|
| Metadata-first | Applications are defined in metadata, not hardcoded. |
| Runtime-driven | One runtime runs many applications. |
| Database-agnostic | PostgreSQL is the primary platform; Oracle and others are adapters. |
| Developer-friendly | Source control, CLI, tests, CI/CD. |
| Enterprise-ready | Security, audit, workflow, permissions. |
| Open-source-first | Core features are not locked behind a commercial license. |
| AI-native | Metadata is easy to generate, inspect, validate and modify by AI. |
| Portable | Self-hosted, Docker, Kubernetes, cloud. |
| Extensible | Plugin and component APIs. |
| No vendor lock-in | Metadata is exportable and human-readable. |

## Target users

- Enterprise application developers
- Oracle APEX developers moving beyond the Oracle ecosystem
- IT application / techno-functional consultants
- Business analysts and citizen developers
- Solution architects and IT development managers

## Target applications

ERP extensions · purchase requisition · approval applications · inventory · finance & treasury ·
asset management · service desk · contract management · project management · HR self-service ·
audit & risk management · dashboards & reporting · data entry.

## Product modes

| Mode | Description |
|---|---|
| Developer | Build, edit and test applications |
| Runtime | Run published applications |
| Admin | Manage users, roles, environments |
| API | Application APIs |
| CLI | Export, import, deploy, validate |
| AI | Generate and edit application metadata |

## The first killer feature

> Build a complete enterprise CRUD application in minutes — including approval workflow,
> authorization, audit trail and deployment.

Reference scenario: a **Purchase Request** application (header form, detail grid, LOVs, validation,
approval, notification, audit, dashboard, deployment) built in 10–30 minutes. The goal is not to
beat Oracle APEX on feature count; it is to prove that common enterprise workflows are easier to
build and run anywhere.

## Not building an APEX clone

We deliberately do **not** replicate every APEX component, dynamic action, PL/SQL API, Interactive
Grid feature, Universal Theme detail, plugin or Builder screen. *Build the 20 % of features that
cover 80 % of enterprise applications.*

## Ecosystem: PANDAWA, APEX2NEXT and RustAPEX

```text
Oracle APEX application
        │
        ▼
  APEX metadata ──► PANDAWA Migration Analyzer
                     ├─ page / component mapping
                     ├─ SQL and PL/SQL analysis
                     ├─ security mapping
                     └─ dependency mapping
                        │
               ┌────────┴────────┐
               ▼                 ▼
           RustAPEX          APEX2NEXT
       (Rust runtime +    (generated Next.js +
         PostgreSQL)         PostgreSQL)
```

| Oracle APEX | RustAPEX |
|---|---|
| Application | Application definition |
| Page / Region / Item | Page / Region / Item |
| Button | Button (action) |
| Dynamic Action | Declarative action |
| LOV | LOV |
| Authorization scheme | RBAC role |
| Authentication scheme | Authentication provider |
| Interactive Report | Report component |
| Interactive Grid | Editable grid |
| Process | Server action |
| Shared component | Reusable component |
| REST data source | REST adapter |

Migration reports classify each object as *fully supported*, *supported with changes*, *requires
manual conversion*, *unsupported* or *security review required*.
