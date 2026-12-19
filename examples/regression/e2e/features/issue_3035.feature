@check_issue_3035
Feature: Selecting another note before deleting the current one

	Scenario: Only surviving rows react to the selection
		Given I see the app
		When I wait 500ms
		And I select the link 3035
		Then I see notes has the text 1*2
		When I click the button delete
		Then I see notes has the text 2*
		And I see stale has the text false
