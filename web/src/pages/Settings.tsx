import { useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Card, CardContent, CardHeader, CardTitle, CardDescription } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { getApiKey, setApiKey as storeApiKey, isValidKey } from '@/lib/auth'
import { connectWebSockets } from '@/lib/websocket'

export default function Settings() {
  const queryClient = useQueryClient()
  const [apiKey, setApiKey] = useState(getApiKey)
  const [saved, setSaved] = useState(false)

  const handleSave = () => {
    storeApiKey(apiKey.trim())
    connectWebSockets()
    queryClient.invalidateQueries()
    setSaved(true)
  }

  return (
    <div className="space-y-6">
      <h1 className="text-3xl font-bold">Settings</h1>

      <Card>
        <CardHeader>
          <CardTitle>API Configuration</CardTitle>
          <CardDescription>
            The key is kept only in this tab. The RPC endpoint and dry run mode are set on the server.
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="space-y-2">
            <label htmlFor="api-key" className="block text-sm font-medium">API Key</label>
            <input
              id="api-key"
              type="password"
              value={apiKey}
              onChange={(e) => {
                setApiKey(e.target.value)
                setSaved(false)
              }}
              placeholder="Enter your API key"
              className="w-full px-3 py-2 rounded-md border bg-background"
            />
            {!isValidKey(apiKey.trim()) && (
              <p role="alert" className="text-sm text-yellow-500">
                Keys only have letters, numbers, - and _. Copy it again, without spaces or quotes.
              </p>
            )}
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>About</CardTitle>
        </CardHeader>
        <CardContent className="space-y-2">
          <div className="flex justify-between">
            <span className="text-muted-foreground">Version</span>
            <span>{__APP_VERSION__}</span>
          </div>
          <div className="flex justify-between">
            <span className="text-muted-foreground">License</span>
            <span>MIT / Apache-2.0</span>
          </div>
        </CardContent>
      </Card>

      <div className="flex items-center justify-end gap-4">
        {saved && <span className="text-sm text-muted-foreground">Settings saved</span>}
        <Button onClick={handleSave}>Save Settings</Button>
      </div>
    </div>
  )
}
