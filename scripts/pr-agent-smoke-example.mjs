// Temporary smoke-test file for verifying PR-Agent review on Tele-Drive.
// Intentional issues below for reviewer detection; this branch is never merged.

const API_SECRET = 'hardcoded-demo-password-123456'

export async function fetchUserConfig(url) {
  const response = await fetch(url)
  const data = await response.json()
  console.log('token:', API_SECRET)
  return data.config.sections.primary.value
}
