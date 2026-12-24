# CLMM LP Dashboard

A modern web dashboard for the CLMM Liquidity Provider Strategy Optimizer.

## Features

- **Dashboard**: Portfolio overview with total value, PnL, fees earned, and impermanent loss
- **Positions**: View and manage LP positions with real-time updates
- **Strategies**: Create, configure, and monitor automated LP strategies
- **Pools**: Browse the Orca pools with the most volume, and their price history
- **Settings**: API key

## Tech Stack

- **React 19** - UI framework
- **TypeScript** - Type safety
- **Vite** - Build tool
- **TailwindCSS** - Styling
- **React Query** - Data fetching and caching
- **React Router** - Client-side routing
- **Lucide React** - Icons

## Getting Started

### Prerequisites

- Node.js 22.22+
- npm

### Installation

```bash
# Navigate to web directory
cd web

# Install dependencies
npm ci

# Start development server
npm run dev
```

The dashboard will be available at `http://localhost:3000`.

### Build for Production

```bash
npm run build
```

The built files will be in the `dist` directory.

## Configuration

The development server proxies `/api` to `http://localhost:8080`: change it in
`vite.config.ts`. In production, nginx does the same (`Docker/nginx.conf`).

Set the API key in the Settings page. It is only kept in that tab.

## API Types

`src/lib/schema.ts` is generated from the API. Update it after changing the API (it needs
Rust). The CI checks it:

```bash
npm run api-types
```

## Project Structure

```
web/
├── src/
│   ├── components/     # Reusable UI components
│   │   ├── ui/         # Base UI components (Button, Card, etc.)
│   │   └── Layout.tsx  # Main layout with sidebar
│   ├── hooks/          # Custom React hooks
│   ├── lib/            # Utilities and API client
│   │   ├── api.ts      # API client functions
│   │   ├── schema.ts   # Types generated from the API
│   │   ├── utils.ts    # Utility functions
│   │   └── websocket.ts # WebSocket client
│   ├── pages/          # Page components
│   │   ├── Dashboard.tsx
│   │   ├── Positions.tsx
│   │   ├── PositionDetail.tsx
│   │   ├── Strategies.tsx
│   │   ├── StrategyDetail.tsx
│   │   ├── Pools.tsx
│   │   ├── PoolDetail.tsx
│   │   └── Settings.tsx
│   ├── App.tsx         # Main app component
│   ├── main.tsx        # Entry point
│   └── index.css       # Global styles
├── package.json
├── eslint.config.js
├── tsconfig.json
└── vite.config.ts
```

## API Integration

The dashboard communicates with the CLMM LP API server via:

- **REST API**: For CRUD operations on positions, strategies, and pools
- **WebSocket**: For real-time position updates and alerts

See the API documentation at `/docs` on the running API server.

## License

MIT / Apache-2.0
