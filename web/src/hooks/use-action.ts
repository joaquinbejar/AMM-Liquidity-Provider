import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from '@/hooks/use-toast'

/** A request that changes something: shows how it went, and refreshes the queries it affects. */
export function useAction<Input, Output>(
  run: (input: Input) => Promise<Output>,
  options: {
    refresh: string[]
    /** Text for the user. By default, the message of the server. */
    message?: (output: Output) => string | undefined
    onSuccess?: (output: Output) => void
  },
) {
  const queryClient = useQueryClient()

  return useMutation({
    mutationFn: run,
    onSuccess: (output) => {
      const message = (output as { message?: string }).message
      toast({ description: options.message ? options.message(output) : message })
      options.onSuccess?.(output)
    },
    onError: (error) => {
      toast({ title: 'Something went wrong', description: error.message, variant: 'destructive' })
    },
    // Also after an error: the server may have changed anyway
    onSettled: () =>
      Promise.all(options.refresh.map((key) => queryClient.invalidateQueries({ queryKey: [key] }))),
  })
}
